//! Watching a streamed answer go past.
//!
//! A2A streams an answer as Server-Sent Events: `SendStreamingMessage` and
//! `SubscribeToTask` both answer with a stream that begins with a task, or with a
//! message where there is no task to follow, and closes when the task reaches a terminal
//! state (specification 3.1.2 and 9.1). The gateway forwards every byte of that stream
//! as it arrives and reads the states in passing, so the receipt for a streamed handover
//! says where the work ended up rather than that an answer was never seen.
//!
//! The stream is read, never held: a frame is handed on before it is parsed, and
//! nothing here waits for the end of a stream before the caller sees its beginning.

use recorder_core::adapters::a2a;
use serde_json::{json, Map, Value};

/// Events out of a byte stream. Both protocols the gateway reads can answer with a
/// stream, and they divide it into events the same way, so they divide it here once.
#[derive(Debug, Default)]
pub struct Frames {
    /// Bytes of an event that have arrived without the blank line that ends it.
    partial: String,
}

impl Frames {
    /// Whatever events this chunk completed. A chunk is handed on before it is parsed,
    /// so nothing here delays a byte of the answer.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        // A multi-byte character can be split across two frames, so the undecodable tail
        // is kept rather than replaced: replacing it would corrupt the next event.
        self.partial.push_str(&String::from_utf8_lossy(chunk));
        let mut events = Vec::new();
        while let Some(end) = self
            .partial
            .find("\n\n")
            .or_else(|| self.partial.find("\r\n\r\n"))
        {
            let separator = if self.partial[end..].starts_with("\n\n") {
                2
            } else {
                4
            };
            events.push(self.partial.drain(..end + separator).collect());
        }
        events
    }

    /// The `data` of one event, parsed. A comment line, a keep-alive or anything that is
    /// not JSON is not an event as far as either reader is concerned.
    pub fn data(event: &str) -> Option<Value> {
        let mut data = String::new();
        for line in event.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                data.push_str(rest.trim_start());
            }
        }
        if data.is_empty() {
            return None;
        }
        serde_json::from_str::<Value>(&data).ok()
    }
}

/// What has gone past so far. One of these belongs to one streamed response.
#[derive(Debug, Default)]
pub struct Watcher {
    frames: Frames,
    events: u64,
    last_state: Option<String>,
    task_id: Option<String>,
    context_id: Option<String>,
    saw_message: bool,
    error: Option<Value>,
}

impl Watcher {
    pub fn push(&mut self, chunk: &[u8]) {
        for event in self.frames.push(chunk) {
            if let Some(value) = Frames::data(&event) {
                self.read(&value);
            }
        }
    }

    fn read(&mut self, value: &Value) {
        self.events += 1;
        // A stream event carries exactly one of task, message, statusUpdate or
        // artifactUpdate (specification 4.2). Only the first three say anything about
        // where the work ended up.
        if let Some(error) = value.get("error") {
            self.error = Some(error.clone());
        }
        if value.get("message").is_some() {
            self.saw_message = true;
        }
        self.read_value(value);
        // The JSON-RPC binding wraps each event in a response envelope, so the same
        // members appear one level down.
        if let Some(result) = value.get("result") {
            let mut nested = Watcher {
                events: 1,
                ..Default::default()
            };
            nested.read_value(result);
            if nested.last_state.is_some() {
                self.last_state = nested.last_state;
            }
            if self.task_id.is_none() {
                self.task_id = nested.task_id;
            }
            if self.context_id.is_none() {
                self.context_id = nested.context_id;
            }
            self.saw_message |= nested.saw_message;
        }
    }

    fn read_value(&mut self, value: &Value) {
        if value.get("message").is_some() {
            self.saw_message = true;
        }
        // The task this stream is about. A fresh delegation has no task id in the
        // request, because the called agent assigns it, and the first event of the
        // stream is where it appears.
        if self.task_id.is_none() {
            for id in [
                value.get("task").and_then(|task| task.get("id")),
                value.get("statusUpdate").and_then(|u| u.get("taskId")),
                value.get("status_update").and_then(|u| u.get("task_id")),
                value.get("artifactUpdate").and_then(|u| u.get("taskId")),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(id) = id.as_str().filter(|id| !id.is_empty()) {
                    self.task_id = Some(id.to_string());
                    break;
                }
            }
        }
        if self.context_id.is_none() {
            for id in [
                value.get("task").and_then(|task| task.get("contextId")),
                value.get("statusUpdate").and_then(|u| u.get("contextId")),
                value.get("artifactUpdate").and_then(|u| u.get("contextId")),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(id) = id.as_str().filter(|id| !id.is_empty()) {
                    self.context_id = Some(id.to_string());
                    break;
                }
            }
        }
        for place in ["statusUpdate", "status_update", "task"] {
            if let Some(state) = value
                .get(place)
                .and_then(|part| part.get("status"))
                .and_then(|status| status.get("state"))
                .and_then(Value::as_str)
            {
                self.last_state = Some(state.to_string());
            }
        }
        if let Some(state) = value
            .get("status")
            .and_then(|status| status.get("state"))
            .and_then(Value::as_str)
        {
            self.last_state = Some(state.to_string());
        }
    }

    pub fn events(&self) -> u64 {
        self.events
    }

    /// The task the stream was about, where an event named one.
    pub fn task_id(&self) -> Option<&str> {
        self.task_id.as_deref()
    }

    /// The conversation the task belongs to, where an event named one.
    pub fn context_id(&self) -> Option<&str> {
        self.context_id.as_deref()
    }

    /// The outcome of the exchange, from what the stream showed.
    ///
    /// Four endings, and each is recorded as itself. An error event is a failure. A
    /// terminal state is whatever that state means. A stream that carried a message and
    /// no task completed. A stream that closed before any terminal state has an outcome
    /// nobody has observed, which is `unknown`: the task may still be running, and a
    /// later receipt is where its ending belongs.
    pub fn outcome(&self, latency_ms: u64) -> Value {
        let mut outcome = Map::new();
        match (&self.error, &self.last_state) {
            (Some(error), _) => {
                outcome.insert("status".into(), json!("failed"));
                outcome.insert("error_class".into(), json!("stream_error"));
                if let Some(code) = error.get("code").and_then(Value::as_i64) {
                    outcome.insert("code".into(), json!(code.to_string()));
                }
            }
            (None, Some(state)) => {
                let (status, class) = a2a::classify(state);
                outcome.insert("status".into(), json!(status));
                outcome.insert("code".into(), json!(state));
                if let Some(class) = class {
                    outcome.insert("error_class".into(), json!(class));
                }
            }
            (None, None) if self.saw_message => {
                outcome.insert("status".into(), json!("succeeded"));
                outcome.insert("code".into(), json!("message"));
            }
            (None, None) => {
                outcome.insert("status".into(), json!("unknown"));
                outcome.insert(
                    "error_class".into(),
                    json!(if self.events == 0 {
                        "stream_carried_no_events"
                    } else {
                        "stream_ended_without_terminal_state"
                    }),
                );
            }
        }
        outcome.insert("latency_ms".into(), json!(latency_ms));
        Value::Object(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(chunks: &[&str]) -> Watcher {
        let mut watcher = Watcher::default();
        for chunk in chunks {
            watcher.push(chunk.as_bytes());
        }
        watcher
    }

    #[test]
    fn a_stream_that_reaches_a_terminal_state_is_recorded_as_that_state() {
        let watcher = watch(&[
            "data: {\"task\":{\"id\":\"t1\",\"status\":{\"state\":\"TASK_STATE_WORKING\"}}}\n\n",
            "data: {\"statusUpdate\":{\"taskId\":\"t1\",\"status\":{\"state\":\"TASK_STATE_COMPLETED\"}}}\n\n",
        ]);
        let outcome = watcher.outcome(120);
        assert_eq!(outcome["status"], json!("succeeded"));
        assert_eq!(outcome["code"], json!("TASK_STATE_COMPLETED"));
        assert_eq!(watcher.events(), 2);
        assert_eq!(watcher.task_id(), Some("t1"), "the stream named its task");
    }

    #[test]
    fn an_event_split_across_two_chunks_is_still_read() {
        let watcher = watch(&[
            "data: {\"statusUpdate\":{\"status\":{\"sta",
            "te\":\"TASK_STATE_FAILED\"}}}\n\n",
        ]);
        assert_eq!(watcher.outcome(5)["status"], json!("failed"));
    }

    #[test]
    fn a_stream_that_ends_before_a_terminal_state_is_unknown_and_says_why() {
        let watcher =
            watch(&["data: {\"task\":{\"status\":{\"state\":\"TASK_STATE_WORKING\"}}}\n\n"]);
        let outcome = watcher.outcome(9);
        assert_eq!(outcome["status"], json!("unknown"));
        assert_eq!(outcome["error_class"], json!("task_not_terminal"));

        let empty = watch(&[":keep-alive\n\n"]);
        let outcome = empty.outcome(9);
        assert_eq!(outcome["status"], json!("unknown"));
        assert_eq!(outcome["error_class"], json!("stream_carried_no_events"));
    }

    #[test]
    fn the_json_rpc_envelope_around_an_event_is_seen_through() {
        let watcher = watch(&[
            "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"statusUpdate\":{\"status\":{\"state\":\"completed\"}}}}\n\n",
        ]);
        assert_eq!(watcher.outcome(1)["status"], json!("succeeded"));
    }

    #[test]
    fn a_message_only_stream_completed_and_had_no_task_to_follow() {
        let watcher = watch(&["data: {\"message\":{\"role\":\"ROLE_AGENT\"}}\n\n"]);
        let outcome = watcher.outcome(3);
        assert_eq!(outcome["status"], json!("succeeded"));
        assert_eq!(outcome["code"], json!("message"));
    }
}
