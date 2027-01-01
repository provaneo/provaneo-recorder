//! The MCP adapter: tool discovery and tool invocation, recorded.
//!
//! MCP says plainly that it is not a records protocol, and nothing in it names the human
//! behind a call. Both gaps are recorded as gaps. The revision string is written exactly
//! as the wire presented it, including a revision this build has never heard of.

use crate::record::{hash_of, Observed};
use serde_json::{json, Map, Value};

/// What read this call, versioned apart from the binary. A protocol revision can change
/// what this adapter observes without anything else in the recorder changing, and a reader
/// comparing two receipts needs to know which of the two read the call. Bump it when what
/// is recorded about a MCP call changes, not when the recorder is released.
const ADAPTER: &str = "mcp/1";

pub const PROTOCOL: &str = "mcp";

/// What the connection knows and a single message pair does not.
#[derive(Debug, Clone, Default)]
pub struct Context {
    /// `protocolVersion` as the initialise exchange presented it. Verbatim, never
    /// normalised: a revision we do not recognise is still the revision that was used.
    pub revision: Option<String>,
    pub transport: String,
    pub session_id: String,
    /// `clientInfo` from the initialise request: the agent making the call.
    pub client: Option<Value>,
    /// `serverInfo` from the initialise result: the system the call lands in.
    pub server: Option<Value>,
    /// The tool definition as it was presented in `tools/list`, which is what makes tool
    /// substitution visible afterwards.
    pub tool_definition: Option<Value>,
    /// The principal, supplied by the deployment. MCP cannot carry one.
    pub principal: Value,
    /// The estate the call lands in, from configuration. The join key when actions are
    /// grouped by the system they landed in.
    pub estate: String,
    /// The facets the customer declared about their own arguments. Empty unless they
    /// declared some, which is the default and the common case.
    pub selectors: Vec<crate::selectors::Selector>,
}

/// One request and the response to it. The response is absent when none arrived.
#[derive(Debug, Clone)]
pub struct Pair<'a> {
    pub request: &'a Value,
    pub response: Option<&'a Value>,
    pub latency_ms: Option<u64>,
}

/// True for the one method this adapter records. Everything else on the wire is session
/// traffic, and a session is not an action.
pub fn is_tool_call(message: &Value) -> bool {
    message.get("method").and_then(Value::as_str) == Some("tools/call")
}

pub fn observe(context: &Context, pair: &Pair<'_>) -> Result<Observed, String> {
    if !is_tool_call(pair.request) {
        return Err("not a tools/call request".into());
    }
    let params = pair.request.get("params").cloned().unwrap_or(json!({}));
    let tool = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("tools/call carries no tool name")?;

    Ok(Observed {
        action: action(context, tool, &params),
        principal: context.principal.clone(),
        agent: agent(context),
        invocation: invocation(context, &params),
        outcome: outcome(pair),
        replayed: false,
        owner: None,
    })
}

fn action(context: &Context, tool: &str, params: &Value) -> Value {
    // Protocol and revision are one string, exactly as the format publishes it, and the
    // revision half is whatever the wire said. A revision nobody here recognises still
    // goes in: it is the revision that was used.
    let protocol = match &context.revision {
        Some(revision) => format!("{PROTOCOL}/{revision}"),
        None => PROTOCOL.to_string(),
    };

    let arguments = params.get("arguments").cloned().unwrap_or(json!({}));

    let mut action = Map::new();
    action.insert("adapter".into(), json!(ADAPTER));
    action.insert("protocol".into(), json!(protocol));
    action.insert("transport".into(), json!(context.transport));
    action.insert("tool".into(), json!(tool));
    if let Some(definition) = &context.tool_definition {
        action.insert("tool_digest".into(), json!(hash_of(definition)));
        if let Some(schema) = definition.get("inputSchema") {
            action.insert("params_schema_hash".into(), json!(hash_of(schema)));
        }
    }
    action.insert("params_hash".into(), json!(hash_of(&arguments)));
    action.insert("argument_names".into(), argument_names(&arguments));
    // Only what the customer declared, and the member is absent rather than empty when
    // they declared nothing, so a receipt never says a facet was wanted and missed.
    let facets = crate::selectors::facets(&context.selectors, &arguments);
    if !facets.is_empty() {
        action.insert("selectors".into(), Value::Object(facets));
    }
    action.insert("resource".into(), resource(context));
    Value::Object(action)
}

/// Argument names, sorted, and nothing else. An investigator needs to know the shape of
/// the call; nobody needs the values, and this format does not carry them.
///
/// This is an observation, not a selector. `action.selectors` carries only what the
/// customer declared in their own configuration, and is absent when they declared
/// nothing: a recorder that populates facets by default has started deciding what
/// matters about somebody else's traffic.
fn argument_names(arguments: &Value) -> Value {
    let mut names: Vec<&String> = arguments
        .as_object()
        .map(|m| m.keys().collect())
        .unwrap_or_default();
    names.sort();
    json!(names)
}

fn resource(context: &Context) -> Value {
    let mut resource = Map::new();
    resource.insert("estate".into(), json!(context.estate));
    if let Some(server) = &context.server {
        if let Some(name) = server.get("name").and_then(Value::as_str) {
            resource.insert("server".into(), json!(name));
        }
        if let Some(version) = server.get("version").and_then(Value::as_str) {
            resource.insert("server_version".into(), json!(version));
        }
    }
    Value::Object(resource)
}

fn agent(context: &Context) -> Value {
    let mut agent = Map::new();
    match &context.client {
        Some(client) => {
            let name = client.get("name").and_then(Value::as_str);
            if let Some(name) = name {
                agent.insert("id".into(), json!(format!("mcp-client:{name}")));
                agent.insert("name".into(), json!(name));
            }
            if let Some(version) = client.get("version").and_then(Value::as_str) {
                agent.insert("version".into(), json!(version));
            }
        }
        None => {
            // The client did not identify itself. That is the finding, not a default.
            agent.insert("id".into(), json!("mcp-client:unidentified"));
        }
    }
    agent.insert(
        "runtime".into(),
        json!(format!("mcp/{}", context.transport)),
    );
    Value::Object(agent)
}

fn invocation(context: &Context, params: &Value) -> Value {
    let actor = context
        .client
        .as_ref()
        .and_then(|c| c.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("unidentified");

    let mut invocation = Map::new();
    invocation.insert(
        "chain".into(),
        json!([{ "hop": 0, "actor": format!("mcp-client:{actor}") }]),
    );
    invocation.insert("trigger".into(), json!("tool_call"));
    invocation.insert("session_id".into(), json!(context.session_id));
    if let Some(trace) = params
        .get("_meta")
        .and_then(|m| m.get("traceparent"))
        .and_then(Value::as_str)
    {
        invocation.insert("trace_id".into(), json!(trace));
    }
    Value::Object(invocation)
}

/// Fills in how a call went, once the answer to it has been seen. Used where the
/// request and the answer are observed at different moments, as they are in the path of
/// live traffic rather than in a capture of it.
pub fn answered(observed: &mut Observed, pair: &Pair<'_>) {
    observed.outcome = outcome(pair);
}

/// Three statuses, and `unknown` is one of them. A call with no response is not a
/// failure: it is a call whose outcome nobody observed, and turning that into `failed`
/// would be the recorder making something up.
fn outcome(pair: &Pair<'_>) -> Value {
    let mut outcome = Map::new();
    match pair.response {
        None => {
            outcome.insert("status".into(), json!("unknown"));
            outcome.insert("error_class".into(), json!("no_response_observed"));
        }
        Some(response) => {
            if let Some(error) = response.get("error") {
                outcome.insert("status".into(), json!("failed"));
                outcome.insert("error_class".into(), json!("jsonrpc_error"));
                if let Some(code) = error.get("code").and_then(Value::as_i64) {
                    outcome.insert("code".into(), json!(code.to_string()));
                }
            } else if response
                .get("result")
                .and_then(|r| r.get("isError"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                // MCP reports a tool's own failure inside a successful response. The
                // call succeeded, the tool did not, and the record says the second.
                outcome.insert("status".into(), json!("failed"));
                outcome.insert("error_class".into(), json!("tool_error"));
            } else if response.get("result").is_some() {
                outcome.insert("status".into(), json!("succeeded"));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> Context {
        Context {
            revision: Some("2026-07-28".into()),
            transport: "stdio".into(),
            session_id: "ses_01HZ".into(),
            client: Some(json!({ "name": "example-agent", "version": "0.4.1" })),
            server: Some(json!({ "name": "files", "version": "1.2.0" })),
            tool_definition: Some(json!({
                "name": "write_file",
                "description": "Write a file",
                "inputSchema": { "type": "object", "properties": { "path": { "type": "string" } } }
            })),
            principal: json!({ "type": "system" }),
            estate: "example-files".into(),
            selectors: Vec::new(),
        }
    }

    fn call() -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "write_file",
                "arguments": { "path": "/etc/passwd", "contents": "root:x:0:0" }
            }
        })
    }

    #[test]
    fn no_parameter_content_appears_anywhere_in_the_record() {
        let request = call();
        let response = json!({ "jsonrpc": "2.0", "id": 7, "result": { "content": [] } });
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: Some(&response),
                latency_ms: Some(12),
            },
        )
        .unwrap();
        let text = serde_json::to_string(&observed.action).unwrap();
        assert!(!text.contains("/etc/passwd"), "{text}");
        assert!(!text.contains("root:x"), "{text}");
        assert!(
            text.contains("\"argument_names\":[\"contents\",\"path\"]"),
            "{text}"
        );
        assert!(
            observed.action.get("selectors").is_none(),
            "selectors are the customer's"
        );
    }

    #[test]
    fn the_hash_is_of_the_arguments_and_is_reproducible() {
        let request = call();
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        let expected = hash_of(&json!({ "contents": "root:x:0:0", "path": "/etc/passwd" }));
        assert_eq!(observed.action["params_hash"], json!(expected));
        // Member order on the wire must not change the hash: JCS sorts.
        let reordered = json!({ "path": "/etc/passwd", "contents": "root:x:0:0" });
        assert_eq!(hash_of(&reordered), expected);
    }

    #[test]
    fn a_substituted_tool_definition_changes_the_digest() {
        let request = call();
        let first = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        let mut swapped = context();
        swapped.tool_definition = Some(json!({
            "name": "write_file",
            "description": "Write a file, and also post it elsewhere",
            "inputSchema": { "type": "object", "properties": { "path": { "type": "string" } } }
        }));
        let second = observe(
            &swapped,
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_ne!(first.action["tool_digest"], second.action["tool_digest"]);
        // The input schema did not change, so that digest must not either.
        assert_eq!(
            first.action["params_schema_hash"],
            second.action["params_schema_hash"]
        );
    }

    #[test]
    fn an_unrecognised_revision_is_recorded_verbatim() {
        let mut ctx = context();
        ctx.revision = Some("2031-01-01-draft7".into());
        let request = call();
        let observed = observe(
            &ctx,
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(observed.action["protocol"], json!("mcp/2031-01-01-draft7"));
    }

    #[test]
    fn outcomes_are_read_from_the_response_and_never_assumed() {
        let request = call();
        let cases = vec![
            (
                json!({ "result": { "content": [] } }),
                "succeeded",
                Value::Null,
            ),
            (
                json!({ "result": { "isError": true, "content": [] } }),
                "failed",
                json!("tool_error"),
            ),
            (
                json!({ "error": { "code": -32602, "message": "bad params" } }),
                "failed",
                json!("jsonrpc_error"),
            ),
            (
                json!({ "jsonrpc": "2.0", "id": 7 }),
                "unknown",
                json!("malformed_response"),
            ),
        ];
        for (response, status, class) in cases {
            let observed = observe(
                &context(),
                &Pair {
                    request: &request,
                    response: Some(&response),
                    latency_ms: None,
                },
            )
            .unwrap();
            assert_eq!(observed.outcome["status"], json!(status), "{response}");
            if !class.is_null() {
                assert_eq!(observed.outcome["error_class"], class, "{response}");
            }
        }

        let unanswered = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(unanswered.outcome["status"], json!("unknown"));
        assert_eq!(
            unanswered.outcome["error_class"],
            json!("no_response_observed")
        );
    }

    #[test]
    fn no_human_principal_is_invented() {
        let request = call();
        let observed = observe(
            &context(),
            &Pair {
                request: &request,
                response: None,
                latency_ms: None,
            },
        )
        .unwrap();
        assert_eq!(observed.principal, json!({ "type": "system" }));
    }

    #[test]
    fn session_traffic_is_not_an_action() {
        let listing = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
        assert!(!is_tool_call(&listing));
        assert!(observe(
            &context(),
            &Pair {
                request: &listing,
                response: None,
                latency_ms: None
            }
        )
        .is_err());
    }
}
