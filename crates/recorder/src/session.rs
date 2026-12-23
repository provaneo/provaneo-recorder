//! What a connection knows: the revision agreed at initialisation, who each side said it
//! was, the tool definitions as they were presented, and the calls still waiting for a
//! response. One mutex, held for microseconds, never across a write.

use recorder_core::adapters::mcp;
use serde_json::Value;
use std::collections::HashMap;

pub struct Session {
    pub context: mcp::Context,
    tools: HashMap<String, Value>,
    pending: HashMap<String, Pending>,
}

pub struct Pending {
    pub request: Value,
    pub at_ms: u64,
}

impl Session {
    pub fn new(context: mcp::Context) -> Self {
        Self {
            context,
            tools: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    /// Responses are matched to requests by the JSON-RPC id, which may be a number or a
    /// string. Both are keyed by their JSON form so that 7 and "7" stay distinct.
    pub fn key(id: &Value) -> String {
        id.to_string()
    }

    pub fn note_request(&mut self, message: &Value, at_ms: u64) {
        if let Some(id) = message.get("id") {
            self.pending.insert(
                Self::key(id),
                Pending {
                    request: message.clone(),
                    at_ms,
                },
            );
        }
    }

    pub fn take_pending(&mut self, id: &Value) -> Option<Pending> {
        self.pending.remove(&Self::key(id))
    }

    /// Everything still waiting when the connection ended.
    pub fn drain_pending(&mut self) -> Vec<Pending> {
        self.pending.drain().map(|(_, pending)| pending).collect()
    }

    /// Reads whatever a server response teaches us about the connection.
    pub fn learn(&mut self, response: &Value) {
        let Some(result) = response.get("result") else {
            return;
        };
        if let Some(revision) = result.get("protocolVersion").and_then(Value::as_str) {
            self.context.revision = Some(revision.to_string());
        }
        if let Some(server) = result.get("serverInfo") {
            self.context.server = Some(server.clone());
        }
        if let Some(tools) = result.get("tools").and_then(Value::as_array) {
            for tool in tools {
                if let Some(name) = tool.get("name").and_then(Value::as_str) {
                    self.tools.insert(name.to_string(), tool.clone());
                }
            }
        }
    }

    /// Reads whatever a client request teaches us. The agent names itself once, at
    /// initialisation, and never again.
    pub fn learn_request(&mut self, request: &Value) {
        if request.get("method").and_then(Value::as_str) == Some("initialize") {
            if let Some(params) = request.get("params") {
                if let Some(client) = params.get("clientInfo") {
                    self.context.client = Some(client.clone());
                }
            }
        }
    }

    /// The context for one call, with the definition of the tool being called as it was
    /// presented to this agent. A tool never listed has no definition, and the receipt
    /// then carries no digest rather than a made-up one.
    pub fn context_for(&self, tool: &str) -> mcp::Context {
        let mut context = self.context.clone();
        context.tool_definition = self.tools.get(tool).cloned();
        context
    }
}
