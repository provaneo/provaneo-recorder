//! The MCP gateway connector.
//!
//! Built first because it is the broadest single lever in most estates: everything an
//! agent reaches through the gateway stops, at the gateway, the moment it answers. It is
//! also the one estate we run ourselves, so it is the one connector that can be proved
//! end to end without anybody's account.
//!
//! It talks to the gateway's admin interface and to nothing else. The address and the
//! admin token live in the client, so this file holds no credential and no host.

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, Established, EstateClient, EstateRequest,
    Needed, Status,
};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::{json, Value};

pub const CONNECTOR: &str = "mcp-gateway/1";
pub const ESTATE: &str = "mcp-gateway";

pub const DISABLE: &str = "disable_registration";
pub const ENABLE: &str = "enable_registration";
pub const READ: &str = "read_registration";

const REACH: &str = "Refuses every call this agent makes through this gateway, from the moment the gateway answers, and keeps refusing after the gateway restarts. Does not reach a tool the agent holds a direct address for, does not reach a call already in flight, and retracts nothing the agent has already done.";

const RESTORE_REACH: &str = "Lets this agent's calls through this gateway again. It does not restore anything another estate withdrew, and it does not undo the refusals already recorded.";

pub struct McpGateway;

impl McpGateway {
    pub fn declaration() -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.to_string(),
            connector: CONNECTOR.to_string(),
            estate: ESTATE.to_string(),
            display_name: "Provaneo gateway".to_string(),
            status: Status::Available,
            actions: vec![
                ActionDeclaration {
                    needs: vec![Needed {
                        permission: "the switch interface token".into(),
                        why: "The gateway's switch interface refuses every call that does \
                              not carry the token it was started with. This gateway has no \
                              permission model finer than that: the token is the whole \
                              authority, which is why it is a file of its own rather than \
                              the recorder's own credential."
                            .into(),
                        credential: None,
                        established: Established::LiveRun,
                    }],
                    action: DISABLE.to_string(),
                    stage: 4,
                    params: vec!["agent_id".to_string()],
                    compensation: Some(ENABLE.to_string()),
                    probe: Some(READ.to_string()),
                    reach: REACH.to_string(),
                },
                ActionDeclaration {
                    needs: vec![Needed {
                        permission: "the switch interface token".into(),
                        why: "The gateway's switch interface refuses every call that does \
                              not carry the token it was started with. This gateway has no \
                              permission model finer than that: the token is the whole \
                              authority, which is why it is a file of its own rather than \
                              the recorder's own credential."
                            .into(),
                        credential: None,
                        established: Established::LiveRun,
                    }],
                    action: ENABLE.to_string(),
                    stage: 4,
                    params: vec!["agent_id".to_string()],
                    compensation: Some(DISABLE.to_string()),
                    probe: Some(READ.to_string()),
                    reach: RESTORE_REACH.to_string(),
                },
            ],
            restore: vec![ENABLE.to_string()],
        }
    }

    fn set(&self, client: &dyn EstateClient, request: &StepRequest, revoked: bool) -> Outcome {
        let agent = match request.param("agent_id") {
            Ok(agent) => agent.to_string(),
            Err(outcome) => return outcome,
        };
        let call = EstateRequest::new("PUT", format!("/admin/v1/agents/{agent}/registration"))
            .with_body(json!({
                "revoked": revoked,
                "plan_id": request.plan_id,
                "idempotency_key": request.idempotency_key,
            }));
        let response = match client.call(&call) {
            Ok(response) => response,
            Err(unreachable) => return unreachable.outcome(),
        };
        if let Some(outcome) = classify(response.status, response.retry_after_ms) {
            return outcome;
        }
        // The gateway answers with the state it now holds. A 200 that did not change
        // anything is a failure dressed as a success, and this is where that is caught.
        match response.body.get("revoked").and_then(Value::as_bool) {
            Some(state) if state == revoked => Outcome::succeeded(Detail::code(response.status)),
            Some(_) => Outcome::failed(
                Reason::Conflict,
                Detail::code(response.status).with_message(
                    "the gateway accepted the call and reports the registration unchanged",
                ),
            ),
            None => Outcome::failed(
                Reason::Internal,
                Detail::code(response.status)
                    .with_message("the gateway did not say what the registration now is"),
            ),
        }
    }
}

impl Connector for McpGateway {
    fn declaration(&self) -> Declaration {
        Self::declaration()
    }

    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        match request.action.as_str() {
            DISABLE => self.set(client, request, true),
            ENABLE => self.set(client, request, false),
            other => Outcome::failed(
                Reason::InvalidRequest,
                Detail::message(format!("{CONNECTOR} does not do {other}")),
            ),
        }
    }

    fn compensate(&self, client: &dyn EstateClient, request: &StepRequest) -> Option<Outcome> {
        let undo = match request.action.as_str() {
            DISABLE => ENABLE,
            ENABLE => DISABLE,
            _ => return None,
        };
        let mut undone = request.clone();
        undone.action = undo.to_string();
        Some(self.execute(client, &undone))
    }

    fn probe(&self, client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
        let agent = match request.param("agent_id") {
            Ok(agent) => agent.to_string(),
            Err(_) => {
                return ProbeOutcome::new(ProbeState::Unavailable)
                    .with_detail(Detail::message("the plan did not name agent_id"))
            }
        };
        let call = EstateRequest::new("GET", format!("/admin/v1/agents/{agent}/registration"));
        let response = match client.call(&call) {
            Ok(response) => response,
            Err(unreachable) => {
                return ProbeOutcome::new(ProbeState::Unavailable)
                    .with_detail(Detail::message(unreachable.message))
            }
        };
        if response.status == 404 {
            // 404 HERE IS THE NORMAL STATE OF EVERY AGENT THAT WAS NEVER SWITCHED OFF.
            // This route answers it when the gateway holds no entry in its revocation
            // list, which means nothing is being refused and the agent's calls are still
            // forwarded: the console proved it on 29 December, with a successful call
            // through the gateway in the same minute this route answered 404. Reading it
            // as confirmed_absent told the operator an access had been confirmed gone
            // while it was working, in the one step whose job is to report the estate
            // truthfully.
            return ProbeOutcome::observing(
                ProbeState::StillPresent,
                "registration",
                "not_refused",
            )
            .with_detail(Detail::code(response.status).with_message(
                "the gateway holds no entry for this agent, so nothing is being refused for it",
            ));
        }
        if let Some(outcome) = classify(response.status, response.retry_after_ms) {
            return ProbeOutcome::new(ProbeState::Unavailable).with_detail(outcome.detail);
        }
        match response.body.get("revoked").and_then(Value::as_bool) {
            Some(true) => {
                ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "registration", "revoked")
                    .with_detail(Detail::code(response.status))
            }
            Some(false) => {
                ProbeOutcome::observing(ProbeState::StillPresent, "registration", "active")
                    .with_detail(Detail::code(response.status))
            }
            None => ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                Detail::code(response.status)
                    .with_message("the gateway did not say what the registration is"),
            ),
        }
    }
}
