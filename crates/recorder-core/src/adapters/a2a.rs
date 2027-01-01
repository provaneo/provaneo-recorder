//! The A2A adapter: one agent handing work to another, recorded.
//!
//! A2A says in its own words that it is not a commitment, payment or dispute protocol.
//! The delegation exists in the traffic and is retained nowhere, which is the gap this
//! adapter writes down.
//!
//! Two method spellings are live at the time of writing. Version 0.3 used slash-style
//! JSON-RPC names, `message/send` and `tasks/get`. Version 1.0 renamed the operations
//! to `SendMessage` and `GetTask`, and deployments of both are in the field. The adapter
//! accepts either and records the revision exactly as the connection presented it,
//! because the revision in use is a fact about the call and not a thing to normalise.

use crate::record::{hash_of, Observed};
use serde_json::{json, Map, Value};

/// What read this call, versioned apart from the binary. A protocol revision can change
/// what this adapter observes without anything else in the recorder changing, and a reader
/// comparing two receipts needs to know which of the two read the call. Bump it when what
/// is recorded about a A2A call changes, not when the recorder is released.
const ADAPTER: &str = "a2a/1";

pub const PROTOCOL: &str = "a2a";

/// What the connection knows and a single message pair does not.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// The value of the `A2A-Version` header, verbatim. The specification reads an
    /// absent or empty header as 0.3, and the adapter records that rather than guessing.
    pub revision: Option<String>,
    pub transport: String,
    /// The agent making the call: name and version from its own card, where the
    /// deployment knows them.
    pub caller: Option<Value>,
    /// The agent being called, from its published card.
    pub callee: Option<Value>,
    /// The principal, supplied by the deployment.
    pub principal: Value,
    /// The estate the work lands in.
    pub estate: String,
}

#[derive(Debug, Clone)]
pub struct Pair<'a> {
    pub request: &'a Value,
    pub response: Option<&'a Value>,
    pub latency_ms: Option<u64>,
}

/// The methods that hand work to another agent. Reading a task's state is not an action:
/// it is somebody asking how the action went.
///
/// Four of the six spellings are JSON-RPC and gRPC, where the operation is named in the
/// message. The other two are the HTTP+JSON binding, where the operation is the path:
/// `POST /message:send` and `POST /message:stream`. A caller of this function that read
/// the operation from a path passes the path's own spelling, so that the record says
/// which binding was used rather than a normalised name that was never on the wire.
pub fn is_send(message: &Value) -> bool {
    matches!(
        message.get("method").and_then(Value::as_str),
        Some(
            "message/send"
                | "message/stream"
                | "SendMessage"
                | "SendStreamingMessage"
                | "message:send"
                | "message:stream"
        )
    )
}

pub fn observe(context: &Context, pair: &Pair<'_>) -> Result<Observed, String> {
    if !is_send(pair.request) {
        return Err("not an A2A send".into());
    }
    let method = pair.request["method"].as_str().unwrap_or_default();
    let params = pair.request.get("params").cloned().unwrap_or(json!({}));
    let message = params.get("message").cloned().unwrap_or(json!({}));

    let mut observed = Observed {
        action: action(context, method, &message, &params),
        principal: context.principal.clone(),
        agent: agent(context),
        invocation: invocation(context, &message),
        outcome: outcome(pair),
        replayed: false,
        owner: None,
    };
    if let Some(response) = pair.response {
        note_answered_ids(&mut observed, response);
    }
    Ok(observed)
}

/// Fill in what only the answer could tell us.
///
/// A mediating shape sees the request first and the answer later, and two things are
/// only knowable from the answer: how the work went, and the task's identifier where the
/// caller did not name one. A fresh delegation has no task id in the request, because
/// the called agent is the one that assigns it, so without this a live record of a new
/// task could not be joined to the receipts that reference it later. The id is read off
/// the wire, not invented: where the answer does not carry one, none is recorded.
pub fn answered(observed: &mut Observed, pair: &Pair<'_>) {
    observed.outcome = outcome(pair);
    if let Some(response) = pair.response {
        note_answered_ids(observed, response);
    }
}

fn note_answered_ids(observed: &mut Observed, response: &Value) {
    let Some(result) = response.get("result") else {
        return;
    };
    let task = result.get("task").unwrap_or(result);
    if let Some(task_id) = member(task, "id") {
        note(observed, "task_id", task_id);
    }
    if let Some(context_id) = member(task, "contextId").or_else(|| member(task, "context_id")) {
        note(observed, "session_id", context_id);
    }
}

fn member<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

/// Record an identifier the answer carried, and never over one the request named: where
/// the two disagree the request's is the one the caller meant.
pub fn note(observed: &mut Observed, field: &str, value: &str) {
    let Some(invocation) = observed.invocation.as_object_mut() else {
        return;
    };
    if !invocation.contains_key(field) {
        invocation.insert(field.into(), json!(value));
    }
}

fn action(context: &Context, method: &str, message: &Value, params: &Value) -> Value {
    let protocol = match &context.revision {
        Some(revision) if !revision.is_empty() => format!("{PROTOCOL}/{revision}"),
        // An absent version header means 0.3 by the specification's own rule. The record
        // says where that came from rather than presenting it as something observed.
        _ => format!("{PROTOCOL}/0.3-assumed-absent-header"),
    };

    let parts = message.get("parts").cloned().unwrap_or(json!([]));

    let mut action = Map::new();
    action.insert("adapter".into(), json!(ADAPTER));
    action.insert("protocol".into(), json!(protocol));
    action.insert("transport".into(), json!(context.transport));
    // A2A delegates work rather than calling a named function, so the tool is the skill
    // where the caller named one and the method as the wire spelled it otherwise.
    action.insert(
        "tool".into(),
        json!(skill(params, message).unwrap_or(method)),
    );
    action.insert("method".into(), json!(method));
    action.insert("params_hash".into(), json!(hash_of(&parts)));
    action.insert("part_kinds".into(), part_kinds(&parts));
    if let Some(callee) = &context.callee {
        if let Some(digest) = callee.get("card_digest").and_then(Value::as_str) {
            // The callee's card as it was published when the call was made. A card that
            // changes its skills under the same name is visible here and nowhere else.
            action.insert("tool_digest".into(), json!(digest));
        }
    }
    action.insert("resource".into(), resource(context));
    Value::Object(action)
}

fn skill<'a>(params: &'a Value, message: &'a Value) -> Option<&'a str> {
    for place in [
        params.get("metadata").and_then(|m| m.get("skillId")),
        message.get("metadata").and_then(|m| m.get("skillId")),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(skill) = place.as_str() {
            return Some(skill);
        }
    }
    None
}

/// The kinds of part that were sent, sorted and deduplicated. Text, a file, structured
/// data: the shape of what was handed over, never the thing itself.
///
/// The two revisions name the kinds differently and both are recorded as they arrived.
/// 0.3 carried an explicit `kind` of `text`, `file` or `data`. 1.0 made the part a
/// oneof, which ProtoJSON writes as the member itself, so a part is `text`, `raw` (file
/// bytes, base64), `url` (a file by reference) or `data` (structured). A part naming
/// none of them is recorded as unrecognised rather than guessed at.
fn part_kinds(parts: &Value) -> Value {
    let mut kinds: Vec<String> = parts
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|part| {
                    // 0.3 carried an explicit `kind`; 1.0 dropped the discriminator and
                    // identifies a part by which member is present.
                    part.get("kind")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .or_else(|| {
                            for name in ["text", "raw", "url", "data", "file"] {
                                if part.get(name).is_some() {
                                    return Some(name.to_string());
                                }
                            }
                            None
                        })
                        .unwrap_or_else(|| "unrecognised".to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    kinds.sort();
    kinds.dedup();
    json!(kinds)
}

fn resource(context: &Context) -> Value {
    let mut resource = Map::new();
    resource.insert("estate".into(), json!(context.estate));
    if let Some(callee) = &context.callee {
        if let Some(name) = callee.get("name").and_then(Value::as_str) {
            resource.insert("agent".into(), json!(name));
        }
        if let Some(version) = callee.get("version").and_then(Value::as_str) {
            resource.insert("agent_version".into(), json!(version));
        }
    }
    Value::Object(resource)
}

fn agent(context: &Context) -> Value {
    let mut agent = Map::new();
    match &context.caller {
        Some(caller) => {
            if let Some(name) = caller.get("name").and_then(Value::as_str) {
                agent.insert("id".into(), json!(format!("a2a-agent:{name}")));
                agent.insert("name".into(), json!(name));
            }
            if let Some(version) = caller.get("version").and_then(Value::as_str) {
                agent.insert("version".into(), json!(version));
            }
        }
        None => {
            agent.insert("id".into(), json!("a2a-agent:unidentified"));
        }
    }
    agent.insert(
        "runtime".into(),
        json!(format!("a2a/{}", context.transport)),
    );
    Value::Object(agent)
}

/// The delegation, as far as the protocol carries it.
///
/// A2A gives three links and no more: `contextId` groups the conversation, `taskId`
/// names this piece of work, and `referenceTaskIds` names the tasks this one was built
/// on. The chain here is the one hop the call itself shows, from the caller to the agent
/// it called. A longer chain is rebuilt by joining `reference_task_ids` across receipts,
/// which is the only link the protocol actually provides, and the record says that by
/// carrying the identifiers rather than by inventing hops nobody observed.
fn invocation(context: &Context, message: &Value) -> Value {
    let caller = context
        .caller
        .as_ref()
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .map(|name| format!("a2a-agent:{name}"))
        .unwrap_or_else(|| "a2a-agent:unidentified".to_string());
    let callee = context
        .callee
        .as_ref()
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .map(|name| format!("a2a-agent:{name}"))
        .unwrap_or_else(|| "a2a-agent:unidentified".to_string());

    let mut invocation = Map::new();
    invocation.insert(
        "chain".into(),
        json!([
            { "hop": 0, "actor": caller },
            { "hop": 1, "actor": callee },
        ]),
    );
    invocation.insert("trigger".into(), json!(trigger(message)));
    if let Some(context_id) = string_member(message, "contextId", "context_id") {
        invocation.insert("session_id".into(), json!(context_id));
    }
    if let Some(task_id) = string_member(message, "taskId", "task_id") {
        invocation.insert("task_id".into(), json!(task_id));
    }
    let references = message
        .get("referenceTaskIds")
        .or_else(|| message.get("reference_task_ids"));
    if let Some(references) = references.and_then(Value::as_array) {
        if !references.is_empty() {
            invocation.insert("reference_task_ids".into(), json!(references));
        }
    }
    if let Some(trace) = message
        .get("metadata")
        .and_then(|m| m.get("traceparent"))
        .and_then(Value::as_str)
    {
        invocation.insert("trace_id".into(), json!(trace));
    }
    Value::Object(invocation)
}

/// Whose turn produced the message. 1.0 spells the roles `ROLE_USER` and `ROLE_AGENT`,
/// 0.3 spelled them `user` and `agent`, and an unrecognised value is recorded as it was
/// rather than forced into one of the two.
fn trigger(message: &Value) -> String {
    match message.get("role").and_then(Value::as_str) {
        Some("ROLE_USER" | "user") => "user_message".into(),
        Some("ROLE_AGENT" | "agent") => "agent_delegation".into(),
        Some(other) => format!("role:{other}"),
        None => "role_absent".into(),
    }
}

fn string_member<'a>(value: &'a Value, camel: &str, snake: &str) -> Option<&'a str> {
    value
        .get(camel)
        .or_else(|| value.get(snake))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// A task that has not reached a terminal state has an outcome nobody has observed yet.
/// That is `unknown`, and a later receipt records where it ended up.
///
/// Public because a mediating shape learns the outcome after it has already decided
/// whether to forward the call: it observes the request, puts it to the rules, and only
/// then sees how it went. The rest of the record is settled at the request, and this is
/// the one member that is filled in afterwards.
pub fn outcome(pair: &Pair<'_>) -> Value {
    let mut outcome = Map::new();
    match pair.response {
        None => {
            outcome.insert("status".into(), json!("unknown"));
            outcome.insert("error_class".into(), json!("no_response_observed"));
        }
        Some(response) => {
            if let Some(error) = response.get("error") {
                outcome.insert("status".into(), json!("failed"));
                // The HTTP+JSON binding answers an error with a status code and a body,
                // not with a JSON-RPC error object, so the caller says which kind of
                // error it saw. Calling an HTTP status a JSON-RPC error would be a small
                // untruth in the one field an investigation reads first.
                let class = error
                    .get("class")
                    .and_then(Value::as_str)
                    .unwrap_or("jsonrpc_error");
                outcome.insert("error_class".into(), json!(class));
                if let Some(code) = error.get("code").and_then(Value::as_i64) {
                    outcome.insert("code".into(), json!(code.to_string()));
                }
            } else if let Some(state) = task_state(response) {
                let (status, class) = classify(&state);
                outcome.insert("status".into(), json!(status));
                // The state as the wire spelled it, so that a reader is never left
                // guessing which of the two spellings produced this record.
                outcome.insert("code".into(), json!(state));
                if let Some(class) = class {
                    outcome.insert("error_class".into(), json!(class));
                }
            } else if response.get("result").is_some() {
                // A send that answered with a message rather than a task: the exchange
                // completed and there is no task to follow.
                outcome.insert("status".into(), json!("succeeded"));
                outcome.insert("code".into(), json!("message"));
            } else {
                outcome.insert("status".into(), json!("unknown"));
                outcome.insert("error_class".into(), json!("malformed_response"));
            }
        }
    }
    if let Some(latency) = pair.latency_ms {
        outcome.insert("latency_ms".into(), json!(latency));
    }
    Value::Object(outcome)
}

fn task_state(response: &Value) -> Option<String> {
    let result = response.get("result")?;
    let task = result.get("task").unwrap_or(result);
    task.get("status")?
        .get("state")?
        .as_str()
        .map(str::to_string)
}

/// Both spellings of every state, mapped to the three values a receipt has.
///
/// Public because a mediating shape watches a streamed task change state as the stream
/// arrives, and the mapping from a state to an outcome must be the same one wherever
/// the state was read.
pub fn classify(state: &str) -> (&'static str, Option<&'static str>) {
    let plain = state
        .trim_start_matches("TASK_STATE_")
        .to_ascii_lowercase()
        .replace('-', "_");
    match plain.as_str() {
        "completed" => ("succeeded", None),
        "failed" => ("failed", Some("task_failed")),
        "rejected" => ("failed", Some("task_rejected")),
        "canceled" | "cancelled" => ("failed", Some("task_canceled")),
        "submitted" | "working" | "input_required" | "auth_required" => {
            ("unknown", Some("task_not_terminal"))
        }
        _ => ("unknown", Some("task_state_unrecognised")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            revision: Some("1.0".into()),
            transport: "jsonrpc".into(),
            caller: Some(json!({ "name": "planner", "version": "2.1.0" })),
            callee: Some(json!({
                "name": "invoice-agent",
                "version": "0.9.3",
                "card_digest": "sha256:11112222333344445555666677778888999900001111222233334444555566ff"
            })),
            principal: json!({ "type": "system" }),
            estate: "partner-agents".into(),
        }
    }

    fn send() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": "req-9",
            "method": "SendMessage",
            "params": {
                "message": {
                    "messageId": "msg-55",
                    "contextId": "ctx-7f2",
                    "taskId": "task-1180",
                    "referenceTaskIds": ["task-1179", "task-1101"],
                    "role": "ROLE_AGENT",
                    "parts": [
                        { "text": "Pay invoice INV-4471 for 18,400 to Acme Ltd" },
                        { "file": { "name": "invoice.pdf" } }
                    ],
                    "metadata": { "skillId": "invoice.pay" }
                }
            }
        })
    }

    #[test]
    fn the_delegated_instruction_is_hashed_and_not_carried() {
        let request = send();
        let response = json!({
            "jsonrpc": "2.0",
            "id": "req-9",
            "result": { "task": { "id": "task-1180", "status": { "state": "TASK_STATE_COMPLETED" } } }
        });
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: Some(&response),
                latency_ms: Some(2140),
            },
        )
        .unwrap();
        let text = serde_json::to_string(&observed.action).unwrap();
        assert!(!text.contains("INV-4471"), "{text}");
        assert!(!text.contains("Acme"), "{text}");
        assert!(!text.contains("invoice.pdf"), "{text}");
        assert_eq!(observed.action["tool"], json!("invoice.pay"));
        assert_eq!(observed.action["part_kinds"], json!(["file", "text"]));
        assert_eq!(observed.outcome["status"], json!("succeeded"));
    }

    #[test]
    fn the_part_kinds_of_both_revisions_are_recorded_as_they_arrived() {
        // 1.0 writes the oneof member itself; 0.3 carried an explicit discriminator.
        let mut request = send();
        request["params"]["message"]["parts"] = json!([
            { "text": "do the thing" },
            { "raw": "aGVsbG8=", "filename": "invoice.pdf", "mediaType": "application/pdf" },
            { "url": "https://files.example.com/invoice.pdf" },
            { "data": { "amount": 18400 } },
            { "somethingNew": true }
        ]);
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(
            observed.action["part_kinds"],
            json!(["data", "raw", "text", "unrecognised", "url"])
        );
        let text = serde_json::to_string(&observed.action).unwrap();
        assert!(!text.contains("aGVsbG8="), "{text}");
        assert!(!text.contains("invoice.pdf"), "{text}");
        assert!(!text.contains("18400"), "{text}");

        let mut old = send();
        old["params"]["message"]["parts"] = json!([
            { "kind": "text", "text": "hello" },
            { "kind": "file", "file": { "name": "invoice.pdf" } }
        ]);
        let observed = observe(
            &context(),
            &Pair {
                request: &old,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(observed.action["part_kinds"], json!(["file", "text"]));
    }

    #[test]
    fn the_http_json_binding_names_the_operation_by_its_path() {
        let request = json!({
            "method": "message:send",
            "params": { "message": { "taskId": "task-1180", "parts": [{ "text": "go" }] } }
        });
        assert!(is_send(&request));
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(observed.action["method"], json!("message:send"));
        assert_eq!(observed.invocation["task_id"], json!("task-1180"));
    }

    #[test]
    fn an_http_error_is_not_recorded_as_a_json_rpc_one() {
        let request = send();
        let response = json!({ "error": { "code": 503, "class": "http_error" } });
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: Some(&response),
                latency_ms: Some(12),
            },
        )
        .unwrap();
        assert_eq!(observed.outcome["error_class"], json!("http_error"));
        assert_eq!(observed.outcome["code"], json!("503"));
    }

    #[test]
    fn the_hops_and_the_task_links_are_what_the_protocol_showed() {
        let request = send();
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(
            observed.invocation["chain"],
            json!([
                { "hop": 0, "actor": "a2a-agent:planner" },
                { "hop": 1, "actor": "a2a-agent:invoice-agent" },
            ])
        );
        assert_eq!(observed.invocation["session_id"], json!("ctx-7f2"));
        assert_eq!(observed.invocation["task_id"], json!("task-1180"));
        assert_eq!(
            observed.invocation["reference_task_ids"],
            json!(["task-1179", "task-1101"])
        );
        assert_eq!(observed.invocation["trigger"], json!("agent_delegation"));
    }

    #[test]
    fn both_method_spellings_are_recorded_and_neither_is_rewritten() {
        for (method, revision) in [("SendMessage", "1.0"), ("message/send", "0.3")] {
            let mut request = send();
            request["method"] = json!(method);
            let mut ctx = context();
            ctx.revision = Some(revision.into());
            let observed = observe(
                &ctx,
                &Pair {
                    request: &request,
                    response: None,
                    latency_ms: None,
                },
            )
            .unwrap();
            assert_eq!(observed.action["method"], json!(method));
            assert_eq!(
                observed.action["protocol"],
                json!(format!("a2a/{revision}"))
            );
        }
    }

    #[test]
    fn a_missing_version_header_is_recorded_as_the_assumption_it_is() {
        let request = send();
        let mut ctx = context();
        ctx.revision = None;
        let observed = observe(
            &ctx,
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(
            observed.action["protocol"],
            json!("a2a/0.3-assumed-absent-header")
        );
    }

    #[test]
    fn every_task_state_lands_on_one_of_the_three_values() {
        let request = send();
        let cases = vec![
            ("TASK_STATE_COMPLETED", "succeeded"),
            ("TASK_STATE_FAILED", "failed"),
            ("TASK_STATE_REJECTED", "failed"),
            ("TASK_STATE_CANCELED", "failed"),
            ("TASK_STATE_WORKING", "unknown"),
            ("input-required", "unknown"),
            ("completed", "succeeded"),
            ("TASK_STATE_SOMETHING_NEW", "unknown"),
        ];
        for (state, expected) in cases {
            let response = json!({ "result": { "status": { "state": state } } });
            let observed = observe(
                &context(),
                &Pair {
                    request: &request,
                    response: Some(&response),
                    latency_ms: None,
                },
            )
            .unwrap();
            assert_eq!(observed.outcome["status"], json!(expected), "{state}");
            assert_eq!(observed.outcome["code"], json!(state), "{state}");
        }
    }

    #[test]
    fn reading_a_task_is_not_an_action() {
        let get = json!({ "jsonrpc": "2.0", "id": 2, "method": "tasks/get", "params": { "id": "task-1180" } });
        assert!(!is_send(&get));
        assert!(observe(
            &context(),
            &Pair {
                request: &get,
                response: None,
                latency_ms: None
            }
        )
        .is_err());
    }
}
