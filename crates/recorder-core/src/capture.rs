//! Captures: recorded protocol traffic, one exchange a line, replayed into receipts.
//!
//! A capture is how traffic recorded somewhere else, by a proxy, a test harness or a
//! customer sending us a problem, becomes a record without the recorder having to be in
//! the path at the time. It is also exactly the shape of an adapter fixture, so a
//! fixture is a capture and a capture can be checked in as a fixture.
//!
//! ```json
//! { "protocol": "a2a", "context": { }, "request": { }, "response": { }, "latency_ms": 12 }
//! ```

use crate::adapters::{a2a, mcp};
use crate::record::Observed;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub protocol: String,
    #[serde(default)]
    pub context: Value,
    pub request: Value,
    #[serde(default)]
    pub response: Option<Value>,
    #[serde(default)]
    pub latency_ms: Option<u64>,
    /// Fixtures carry the record they must produce. A capture does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    /// Free text, kept so that a fixture can say what it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Defaults the capture does not carry, which come from the recorder's configuration.
pub struct Deployment<'a> {
    pub principal: &'a Value,
    pub estate: &'a str,
    /// Declared facets come from the configuration in force where the replay runs, not
    /// from the capture: a capture is traffic, and what may be recorded about it is the
    /// customer's standing decision.
    pub selectors: &'a [crate::selectors::Selector],
}

impl Entry {
    pub fn parse(line: &str) -> Result<Self, String> {
        serde_json::from_str(line).map_err(|e| format!("not a capture entry: {e}"))
    }

    pub fn observe(&self, deployment: &Deployment<'_>) -> Result<Observed, String> {
        let mut observed = self.observe_protocol(deployment)?;
        // A capture is somebody else's traffic. Its own owner travels with it; the owner
        // in the configuration where the replay runs does not, because that would be a
        // claim about their agent signed by this key. Absent says nothing was declared,
        // which is the truth and is readable as such.
        observed.replayed = true;
        observed.owner = self
            .context
            .get("owner")
            .filter(|owner| !owner.is_null())
            .cloned();
        Ok(observed)
    }

    fn observe_protocol(&self, deployment: &Deployment<'_>) -> Result<Observed, String> {
        let principal = match self.context.get("principal") {
            Some(principal) if !principal.is_null() => principal.clone(),
            _ => deployment.principal.clone(),
        };
        let estate = self
            .context
            .get("estate")
            .and_then(Value::as_str)
            .unwrap_or(deployment.estate)
            .to_string();
        let transport = self
            .context
            .get("transport")
            .and_then(Value::as_str)
            .unwrap_or(match self.protocol.as_str() {
                a2a::PROTOCOL => "jsonrpc",
                _ => "stdio",
            })
            .to_string();
        let revision = self
            .context
            .get("revision")
            .and_then(Value::as_str)
            .map(str::to_string);

        match self.protocol.as_str() {
            mcp::PROTOCOL => mcp::observe(
                &mcp::Context {
                    revision,
                    transport,
                    session_id: self
                        .context
                        .get("session_id")
                        .and_then(Value::as_str)
                        .unwrap_or("ses_replayed")
                        .to_string(),
                    client: member(&self.context, "client"),
                    server: member(&self.context, "server"),
                    tool_definition: member(&self.context, "tool_definition"),
                    principal,
                    estate,
                    selectors: deployment.selectors.to_vec(),
                },
                &mcp::Pair {
                    request: &self.request,
                    response: self.response.as_ref(),
                    latency_ms: self.latency_ms,
                },
            ),
            a2a::PROTOCOL => a2a::observe(
                &a2a::Context {
                    revision,
                    transport,
                    caller: member(&self.context, "caller"),
                    callee: member(&self.context, "callee"),
                    principal,
                    estate,
                },
                &a2a::Pair {
                    request: &self.request,
                    response: self.response.as_ref(),
                    latency_ms: self.latency_ms,
                },
            ),
            other => Err(format!("no adapter for protocol {other}")),
        }
    }
}

/// The four members of a record an adapter produces, as one object. This is what a
/// fixture compares and what a reader diffs.
pub fn as_record(observed: &Observed) -> Value {
    json!({
        "action": observed.action,
        "agent": observed.agent,
        "invocation": observed.invocation,
        "outcome": observed.outcome,
        "principal": observed.principal,
    })
}

fn member(context: &Value, name: &str) -> Option<Value> {
    context.get(name).cloned().filter(|v| !v.is_null())
}
