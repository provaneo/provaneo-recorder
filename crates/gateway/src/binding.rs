//! Reading an A2A request off the wire: which binding it arrived in, which operation it
//! names, and which revision of the protocol the caller asked for.
//!
//! A2A 1.0 defines three bindings over the same application protocol. Two of them are
//! HTTP and are therefore things a gateway can stand in front of: JSON-RPC, where the
//! operation is named in the body, and HTTP+JSON, where the operation is the path. The
//! third is gRPC, which this gateway does not speak; a gRPC call is forwarded as opaque
//! bytes and recorded as not understood rather than guessed at.

use recorder_core::adapters::a2a;
use serde_json::{json, Value};

/// What arrived, as far as the gateway can tell before forwarding anything.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// A send: work handed to another agent, and the thing a receipt exists for.
    Send {
        /// The operation exactly as the wire spelled it, so the record says which
        /// binding was used. `SendMessage` and `message:send` are the same operation and
        /// are not the same fact.
        method: String,
        transport: &'static str,
        /// The request object the operation takes. In the JSON-RPC binding this is
        /// `params`; in the HTTP+JSON binding the body is that object already.
        params: Value,
    },
    /// Anything else: reading a task, listing tasks, fetching a card, a health check.
    /// Forwarded untouched. The reason is kept so the operator can see what went past.
    Other(&'static str),
}

/// The HTTP+JSON binding's two send paths, from specification section 11.3.1.
const REST_SEND: [&str; 2] = ["/message:send", "/message:stream"];

pub fn classify(http_method: &str, path: &str, body: Option<&Value>) -> Call {
    // The JSON-RPC binding is recognised by the body, not the path: section 9 puts no
    // requirement on the path at all, and deployments mount it wherever they like.
    if let Some(body) = body {
        if body.get("jsonrpc").is_some() || body.get("method").and_then(Value::as_str).is_some() {
            return match body.get("method").and_then(Value::as_str) {
                Some(method) if a2a::is_send(body) => Call::Send {
                    method: method.to_string(),
                    transport: "jsonrpc",
                    params: body.get("params").cloned().unwrap_or(json!({})),
                },
                Some(_) => Call::Other("a JSON-RPC method that is not a send"),
                None => Call::Other("a JSON-RPC message with no method"),
            };
        }
    }

    if http_method.eq_ignore_ascii_case("POST") {
        let route = path.split('?').next().unwrap_or(path);
        if let Some(send) = REST_SEND
            .iter()
            .find(|send| route == **send || route.ends_with(**send))
        {
            let method = send.trim_start_matches('/').to_string();
            return match body {
                Some(body) => Call::Send {
                    method,
                    transport: "rest",
                    params: body.clone(),
                },
                // The path says it is a send and the body could not be read as JSON. The
                // call is forwarded and the reason is recorded, because a send that was
                // recorded as something else would be worse than one recorded as unread.
                None => Call::Other("an HTTP+JSON send whose body could not be read"),
            };
        }
    }

    Call::Other("not a send")
}

/// The request as an adapter reads it: the operation and its parameters, in the shape the
/// JSON-RPC binding uses, which is the shape the adapter was written against.
pub fn as_request(method: &str, params: &Value) -> Value {
    json!({ "method": method, "params": params })
}

/// The protocol revision the caller asked for.
///
/// Specification 3.6.1: clients MUST send the `A2A-Version` header, and MAY send it as a
/// request parameter instead. An absent or empty value means 0.3, and that assumption is
/// recorded as an assumption by the adapter rather than presented as something observed.
pub fn revision(header: Option<&str>, query: Option<&str>) -> Option<String> {
    if let Some(value) = header.map(str::trim).filter(|value| !value.is_empty()) {
        return Some(value.to_string());
    }
    let query = query?;
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=')?;
        if key.eq_ignore_ascii_case("A2A-Version") && !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_rpc_send_is_read_from_the_body_whatever_the_path_is() {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "SendMessage",
            "params": { "message": { "role": "ROLE_AGENT" } }
        });
        let call = classify("POST", "/anything", Some(&body));
        assert_eq!(
            call,
            Call::Send {
                method: "SendMessage".into(),
                transport: "jsonrpc",
                params: json!({ "message": { "role": "ROLE_AGENT" } }),
            }
        );
    }

    #[test]
    fn an_http_json_send_is_read_from_the_path_and_the_body_is_the_parameters() {
        let body = json!({ "message": { "role": "ROLE_USER", "parts": [{ "text": "hello" }] } });
        let call = classify("POST", "/a2a/message:send?A2A-Version=1.0", Some(&body));
        assert_eq!(
            call,
            Call::Send {
                method: "message:send".into(),
                transport: "rest",
                params: body,
            }
        );
    }

    #[test]
    fn reading_a_task_is_not_a_send_in_either_binding() {
        let rpc =
            json!({ "jsonrpc": "2.0", "id": 2, "method": "GetTask", "params": { "id": "t1" } });
        assert!(matches!(classify("POST", "/", Some(&rpc)), Call::Other(_)));
        assert!(matches!(classify("GET", "/tasks/t1", None), Call::Other(_)));
        assert!(matches!(
            classify("GET", "/.well-known/agent-card.json", None),
            Call::Other(_)
        ));
    }

    #[test]
    fn the_version_comes_from_the_header_first_and_the_query_second() {
        assert_eq!(revision(Some("1.0"), None).as_deref(), Some("1.0"));
        assert_eq!(
            revision(None, Some("foo=1&A2A-Version=0.3")).as_deref(),
            Some("0.3")
        );
        assert_eq!(
            revision(Some("1.0"), Some("A2A-Version=0.3")).as_deref(),
            Some("1.0")
        );
        // An empty header means 0.3 by the specification's own rule, and the adapter
        // records that rather than this function inventing a value.
        assert_eq!(revision(Some(""), None), None);
        assert_eq!(revision(None, None), None);
    }
}
