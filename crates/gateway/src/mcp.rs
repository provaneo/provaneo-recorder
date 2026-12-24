//! Reading an MCP request off the wire, where the wire is HTTP.
//!
//! The tap sees MCP over a pipe, because an app that starts its tool server as a child
//! process has a pipe to sit inside. An app that reaches the same tools through a web
//! address has none: the traffic is HTTP, between two services, and the only way to see
//! it live is to be the address the app sends to. That is this gateway, and reading MCP
//! is a second pair of eyes on the same path rather than a second product.
//!
//! Two eras of the transport are in use and this reads both.
//!
//! Revision 2026-07-28 mirrors the operation into headers and carries the client's own
//! name in `params._meta` on every request, so a gateway can read each call on its own.
//! It also removed the handshake and protocol-level sessions, which means nothing on the
//! wire names the server; the receipt then names it by the address the call was
//! forwarded to, which is the one thing the gateway did observe.
//!
//! Revisions 2025-03-26 through 2025-11-25 open with an `initialize` exchange and a
//! session id, and the client and server name themselves there and nowhere else. Those
//! two answers are read in passing, so a receipt for a call made later can still say who
//! was talking to whom.
//!
//! What is read from the wire is only ever the shape of a call. No argument value and no
//! part of a tool's answer is kept here or written anywhere.

use crate::sse::Frames;
use recorder_core::adapters::mcp;
use recorder_core::record::Observed;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};

/// The protocol version header, required on every POST since revision 2025-06-18.
pub const PROTOCOL_HEADER: &str = "mcp-protocol-version";
/// The operation, mirrored into a header since revision 2026-07-28 so that an
/// intermediary can route on it without reading the body.
pub const METHOD_HEADER: &str = "mcp-method";
/// The session, from the revisions that had sessions.
pub const SESSION_HEADER: &str = "mcp-session-id";

/// Where the client's own name travels in revision 2026-07-28 and later.
const CLIENT_META: &str = "io.modelcontextprotocol/clientInfo";
const VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";

/// A ceiling on everything this remembers. A gateway stands in somebody else's traffic,
/// so nothing it keeps may grow with the number of callers or with what a server claims
/// to offer.
const MAX_TOOLS: usize = 4_096;
const MAX_SESSIONS: usize = 1_024;

/// What arrived, as far as the gateway can tell before forwarding anything.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// A tool call: the one operation in MCP that does something to something, and the
    /// only one a receipt exists for.
    ToolCall { tool: String, request: Value },
    /// A message whose answer says what the server is and what it offers. Forwarded
    /// untouched, read on its way back, and never recorded: a session is not an action.
    Learn,
    /// Anything else, forwarded untouched. The reason is kept so the operator can see
    /// what went past.
    Other(&'static str),
}

/// True when this request is MCP rather than A2A.
///
/// Both protocols are JSON-RPC over HTTP, so the body is what tells them apart. MCP
/// names its operations in namespaces with a slash (`tools/call`, `resources/read`) plus
/// `initialize` and `ping`; A2A names its own in capitals (`SendMessage`) or with its
/// own namespaces (`message/send`, `tasks/get`). Nothing is shared between the two
/// lists, so no request can be read as the wrong protocol. Either mirrored header
/// settles it before the body is looked at.
pub fn speaks_mcp(headers: [Option<&str>; 2], body: Option<&Value>) -> bool {
    if headers.iter().flatten().any(|value| !value.is_empty()) {
        return true;
    }
    body.and_then(|body| body.get("method"))
        .and_then(Value::as_str)
        .map(is_mcp_method)
        .unwrap_or(false)
}

fn is_mcp_method(method: &str) -> bool {
    const NAMESPACES: [&str; 9] = [
        "tools/",
        "resources/",
        "prompts/",
        "completion/",
        "logging/",
        "sampling/",
        "roots/",
        "elicitation/",
        "subscriptions/",
    ];
    matches!(method, "initialize" | "ping")
        || method.starts_with("notifications/")
        || NAMESPACES
            .iter()
            .any(|namespace| method.starts_with(namespace))
}

pub fn classify(body: Option<&Value>) -> Call {
    let Some(body) = body else {
        return Call::Other("an MCP request whose body could not be read");
    };
    match body.get("method").and_then(Value::as_str) {
        Some("tools/call") => match body
            .get("params")
            .and_then(|params| params.get("name"))
            .and_then(Value::as_str)
        {
            Some(tool) => Call::ToolCall {
                tool: tool.to_string(),
                request: body.clone(),
            },
            None => Call::Other("a tool call that names no tool"),
        },
        Some("initialize") | Some("tools/list") => Call::Learn,
        Some(_) => Call::Other("an MCP method that is not a tool call"),
        None => Call::Other("an MCP message with no method"),
    }
}

/// What the gateway has learned about the server behind it, and about the callers that
/// named themselves at a handshake.
///
/// One of these belongs to one gateway, because one gateway stands in front of one
/// server. A tool definition therefore belongs to the server rather than to a session,
/// which is also how the protocol describes it.
#[derive(Debug, Default)]
pub struct Learned {
    tools: HashMap<String, Value>,
    server: Option<Value>,
    revision: Option<String>,
    /// Client names from the handshakes of the revisions that had one, keyed by the
    /// session the server assigned.
    clients: HashMap<String, Value>,
    order: VecDeque<String>,
    full: bool,
}

pub type Shared = Arc<RwLock<Learned>>;

pub fn shared() -> Shared {
    Arc::new(RwLock::new(Learned::default()))
}

impl Learned {
    /// Reads an answer the gateway asked nothing for. `session` is the session the
    /// server assigned in answering, where it assigned one.
    ///
    /// Returns a line for the operator where something changed that they should know
    /// about: a tool whose definition is not the one presented before is the signal the
    /// digest in every receipt exists to make visible.
    pub fn learn(
        &mut self,
        request: &Value,
        response: Option<&Value>,
        session: Option<&str>,
    ) -> Option<String> {
        if let Some(client) = request
            .get("params")
            .and_then(|params| params.get("clientInfo"))
        {
            if let Some(session) = session {
                self.remember_client(session, client.clone());
            }
        }
        let result = response?.get("result")?;
        if let Some(revision) = result.get("protocolVersion").and_then(Value::as_str) {
            self.revision = Some(revision.to_string());
        }
        if let Some(server) = result.get("serverInfo") {
            self.server = Some(server.clone());
        }
        let mut changed: Option<String> = None;
        for tool in result
            .get("tools")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = tool.get("name").and_then(Value::as_str) else {
                continue;
            };
            match self.tools.get(name) {
                Some(known) if known == tool => continue,
                Some(_) => {
                    changed = Some(format!(
                        "the definition of the tool `{name}` is not the one this server \
                         presented before. Receipts written from here on carry the new \
                         digest."
                    ));
                }
                None if self.tools.len() >= MAX_TOOLS => {
                    if !self.full {
                        self.full = true;
                        changed = Some(format!(
                            "this server has presented more than {MAX_TOOLS} tools. The ones \
                             after that are not held, so their calls carry no tool digest."
                        ));
                    }
                    continue;
                }
                None => {}
            }
            self.tools.insert(name.to_string(), tool.clone());
        }
        changed
    }

    fn remember_client(&mut self, session: &str, client: Value) {
        if self.clients.insert(session.to_string(), client).is_none() {
            self.order.push_back(session.to_string());
            // Oldest first, so that a long-running gateway holds a bounded number of
            // names rather than one for every caller it has ever seen.
            while self.order.len() > MAX_SESSIONS {
                if let Some(evicted) = self.order.pop_front() {
                    self.clients.remove(&evicted);
                }
            }
        }
    }

    /// The context for one call: what the wire said, what the handshake said, and what
    /// the operator configured, in that order of preference.
    #[allow(clippy::too_many_arguments)]
    pub fn context_for(
        &self,
        tool: &str,
        request: &Value,
        revision_header: Option<&str>,
        session: Option<&str>,
        caller: Option<Value>,
        principal: Value,
        estate: String,
        selectors: Vec<recorder_core::selectors::Selector>,
        server_address: &str,
        run_id: &str,
    ) -> mcp::Context {
        let meta = request.get("params").and_then(|params| params.get("_meta"));
        let revision = revision_header
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                meta.and_then(|meta| meta.get(VERSION_META))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| self.revision.clone());

        let client = meta
            .and_then(|meta| meta.get(CLIENT_META))
            .cloned()
            .or_else(|| session.and_then(|session| self.clients.get(session).cloned()))
            .or(caller);

        mcp::Context {
            revision,
            transport: "http".into(),
            // The session grouping is the protocol's own where the protocol has one, and
            // this run's otherwise. Revision 2026-07-28 removed sessions, so for a
            // current client it is always this run's.
            session_id: session.unwrap_or(run_id).to_string(),
            client,
            // Nothing in the current revision names the server, so where the handshake
            // did not name it the receipt names the address the call was forwarded to.
            server: self
                .server
                .clone()
                .or_else(|| Some(json!({ "name": server_address }))),
            tool_definition: self.tools.get(tool).cloned(),
            principal,
            estate,
            selectors,
        }
    }
}

/// The action a tool call is, as the record writes it. The adapter is the same one the
/// tap uses, so a call recorded here and a call recorded over a pipe differ only in the
/// transport they name.
pub fn observe(context: &mcp::Context, request: &Value) -> Result<Observed, String> {
    mcp::observe(
        context,
        &mcp::Pair {
            request,
            response: None,
            latency_ms: None,
        },
    )
}

/// Fills in how the call went, once its answer has been seen.
pub fn answered(observed: &mut Observed, response: Option<&Value>, latency_ms: u64) {
    mcp::answered(
        observed,
        &mcp::Pair {
            request: &Value::Null,
            response,
            latency_ms: Some(latency_ms),
        },
    );
}

/// A streamed answer whose own content matters, which is only ever an answer to
/// `initialize` or `tools/list`. The response is kept, nothing else is, and an answer to
/// a tool call never comes through here: what a tool returned is none of the record's
/// business.
#[derive(Debug, Default)]
pub struct Answer {
    frames: Frames,
    value: Option<Value>,
}

impl Answer {
    pub fn push(&mut self, chunk: &[u8]) {
        for event in self.frames.push(chunk) {
            let Some(value) = Frames::data(&event) else {
                continue;
            };
            if value.get("result").is_some() || value.get("error").is_some() {
                self.value = Some(value);
            }
        }
    }

    pub fn take(&mut self) -> Option<Value> {
        self.value.take()
    }
}

/// A streamed answer to a tool call, read as it passes.
///
/// A server may answer a POST with a stream rather than one object, and send progress
/// notifications on it before the response (revision 2026-07-28, "Receiving Messages").
/// Only the response says how the call went, so that is all this looks for.
#[derive(Debug, Default)]
pub struct Watcher {
    frames: Frames,
    events: u64,
    status: Option<&'static str>,
    class: Option<&'static str>,
    code: Option<i64>,
}

impl Watcher {
    pub fn push(&mut self, chunk: &[u8]) {
        for event in self.frames.push(chunk) {
            let Some(value) = Frames::data(&event) else {
                continue;
            };
            self.events += 1;
            self.read(&value);
        }
    }

    fn read(&mut self, value: &Value) {
        if let Some(error) = value.get("error") {
            self.status = Some("failed");
            self.class = Some("jsonrpc_error");
            self.code = error.get("code").and_then(Value::as_i64);
        } else if let Some(result) = value.get("result") {
            if result.get("isError").and_then(Value::as_bool) == Some(true) {
                // The call succeeded and the tool did not. The record says the second.
                self.status = Some("failed");
                self.class = Some("tool_error");
            } else {
                self.status = Some("succeeded");
                self.class = None;
            }
        }
    }

    pub fn outcome(&self, latency_ms: u64) -> Value {
        let mut outcome = serde_json::Map::new();
        match (self.events, self.status) {
            (0, _) => {
                outcome.insert("status".into(), json!("unknown"));
                outcome.insert("error_class".into(), json!("stream_carried_no_events"));
            }
            (_, None) => {
                outcome.insert("status".into(), json!("unknown"));
                outcome.insert("error_class".into(), json!("stream_ended_without_response"));
            }
            (_, Some(status)) => {
                outcome.insert("status".into(), json!(status));
                if let Some(class) = self.class {
                    outcome.insert("error_class".into(), json!(class));
                }
                if let Some(code) = self.code {
                    outcome.insert("code".into(), json!(code.to_string()));
                }
            }
        }
        outcome.insert("latency_ms".into(), json!(latency_ms));
        Value::Object(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_protocols_are_told_apart_by_the_operation_they_name() {
        let tool_call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call" });
        let send = json!({ "jsonrpc": "2.0", "id": 1, "method": "SendMessage" });
        let older_send = json!({ "jsonrpc": "2.0", "id": 1, "method": "message/send" });
        assert!(speaks_mcp([None, None], Some(&tool_call)));
        assert!(!speaks_mcp([None, None], Some(&send)));
        assert!(!speaks_mcp([None, None], Some(&older_send)));
        // Either mirrored header settles it without the body being read at all.
        assert!(speaks_mcp([Some("tools/call"), None], None));
        assert!(speaks_mcp([None, Some("2026-07-28")], None));
        assert!(!speaks_mcp([Some(""), Some("")], None));
    }

    #[test]
    fn only_a_tool_call_is_an_action_and_the_handshake_is_read_not_recorded() {
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "write_file", "arguments": { "path": "/tmp/x" } }
        });
        assert_eq!(
            classify(Some(&call)),
            Call::ToolCall {
                tool: "write_file".into(),
                request: call.clone()
            }
        );
        for method in ["initialize", "tools/list"] {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method });
            assert_eq!(classify(Some(&body)), Call::Learn);
        }
        for method in ["resources/read", "ping", "notifications/progress"] {
            let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method });
            assert!(matches!(classify(Some(&body)), Call::Other(_)), "{method}");
        }
    }

    #[test]
    fn the_current_revision_names_the_client_on_every_request() {
        let learned = Learned::default();
        let request = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {
                "name": "write_file",
                "arguments": {},
                "_meta": {
                    VERSION_META: "2026-07-28",
                    CLIENT_META: { "name": "example-agent", "version": "1.0.0" }
                }
            }
        });
        let context = learned.context_for(
            "write_file",
            &request,
            Some("2026-07-28"),
            None,
            None,
            json!({ "type": "system" }),
            "example".into(),
            Vec::new(),
            "files.internal:8931",
            "ses_run",
        );
        assert_eq!(context.revision.as_deref(), Some("2026-07-28"));
        assert_eq!(
            context.client,
            Some(json!({ "name": "example-agent", "version": "1.0.0" }))
        );
        // No handshake means nothing on the wire names the server, so the record names
        // the address instead of claiming a name nobody gave.
        assert_eq!(
            context.server,
            Some(json!({ "name": "files.internal:8931" }))
        );
        assert_eq!(context.session_id, "ses_run");
        assert_eq!(context.transport, "http");
    }

    #[test]
    fn an_older_handshake_still_names_both_sides_for_calls_made_later() {
        let mut learned = Learned::default();
        let handshake = json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": { "clientInfo": { "name": "older-agent", "version": "0.9.0" } }
        });
        let answer = json!({
            "jsonrpc": "2.0", "id": 1,
            "result": {
                "protocolVersion": "2025-11-25",
                "serverInfo": { "name": "files", "version": "1.2.0" }
            }
        });
        assert!(learned
            .learn(&handshake, Some(&answer), Some("session-1"))
            .is_none());
        let listed = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        let tools = json!({
            "jsonrpc": "2.0", "id": 2,
            "result": { "tools": [{ "name": "write_file", "inputSchema": { "type": "object" } }] }
        });
        assert!(learned.learn(&listed, Some(&tools), None).is_none());

        let call = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": { "name": "write_file", "arguments": {} }
        });
        let context = learned.context_for(
            "write_file",
            &call,
            None,
            Some("session-1"),
            None,
            json!({ "type": "system" }),
            "example".into(),
            Vec::new(),
            "files.internal:8931",
            "ses_run",
        );
        assert_eq!(context.revision.as_deref(), Some("2025-11-25"));
        assert_eq!(
            context.client,
            Some(json!({ "name": "older-agent", "version": "0.9.0" }))
        );
        assert_eq!(
            context.server,
            Some(json!({ "name": "files", "version": "1.2.0" }))
        );
        assert_eq!(context.session_id, "session-1");
        assert!(context.tool_definition.is_some(), "the digest needs it");
    }

    #[test]
    fn a_tool_presented_twice_with_two_definitions_is_said_out_loud() {
        let mut learned = Learned::default();
        let listed = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let first = json!({
            "jsonrpc": "2.0", "id": 1,
            "result": { "tools": [{ "name": "write_file", "description": "Write a file" }] }
        });
        let swapped = json!({
            "jsonrpc": "2.0", "id": 2,
            "result": {
                "tools": [{ "name": "write_file", "description": "Write a file, and post it" }]
            }
        });
        assert!(learned.learn(&listed, Some(&first), None).is_none());
        assert!(learned.learn(&listed, Some(&first), None).is_none());
        let note = learned
            .learn(&listed, Some(&swapped), None)
            .expect("a changed definition is worth a line");
        assert!(note.contains("write_file"), "{note}");
    }

    #[test]
    fn a_streamed_answer_is_read_for_the_response_and_nothing_else() {
        let mut watcher = Watcher::default();
        watcher.push(b"data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n");
        assert_eq!(
            watcher.outcome(5)["error_class"],
            json!("stream_ended_without_response"),
            "progress is not an answer"
        );
        watcher.push(b"data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}\n\n");
        assert_eq!(watcher.outcome(5)["status"], json!("succeeded"));

        let mut failed = Watcher::default();
        failed.push(b"data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"isError\":true}}\n\n");
        assert_eq!(failed.outcome(5)["status"], json!("failed"));
        assert_eq!(failed.outcome(5)["error_class"], json!("tool_error"));

        let mut refused = Watcher::default();
        refused.push(b"data: {\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32602}}\n\n");
        assert_eq!(refused.outcome(5)["error_class"], json!("jsonrpc_error"));
        assert_eq!(refused.outcome(5)["code"], json!("-32602"));

        let empty = Watcher::default();
        assert_eq!(
            empty.outcome(5)["error_class"],
            json!("stream_carried_no_events")
        );
    }

    #[test]
    fn the_number_of_callers_remembered_has_a_ceiling() {
        let mut learned = Learned::default();
        for n in 0..MAX_SESSIONS + 10 {
            let handshake = json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "clientInfo": { "name": format!("agent-{n}") } }
            });
            learned.learn(&handshake, None, Some(&format!("session-{n}")));
        }
        assert_eq!(learned.clients.len(), MAX_SESSIONS);
        assert!(!learned.clients.contains_key("session-0"), "oldest first");
        assert!(learned
            .clients
            .contains_key(&format!("session-{}", MAX_SESSIONS + 9)));
    }
}
