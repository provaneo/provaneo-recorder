//! Okta.
//!
//! Checked against the Okta management API specification 2026.44.0 and the developer and
//! help documentation on 25 December 2026.
//!
//! An agent in Okta is one of three things and this connector covers all three: an OAuth
//! service application authenticating with the client credentials flow, an AI agent
//! registered as a workload principal under Okta for AI Agents, or an ordinary user
//! account somebody runs an agent as.
//!
//! ## What Okta cannot do, and it is the part that matters most
//!
//! The client credentials flow, which is how a machine identity authenticates, issues an
//! access token and no refresh token. The management API has no call that lists or
//! revokes an access token issued that way, and the token revocation endpoint needs the
//! token itself together with the client's own authentication, which a third party does
//! not have. Deactivating the application stops the next token being issued. A token
//! already issued is accepted by anything that checks its signature and expiry rather
//! than asking Okta about it, for up to the hour the org authorisation server gives it.
//! Okta's own introspection endpoint is the only thing that sees the revocation at once.
//!
//! ## What is deliberately absent
//!
//! Okta's user deactivation, which Okta's own documentation calls destructive and says
//! cannot be recovered. The connector suspends instead: sign-in is blocked and every
//! group and application assignment is kept, so lifting it restores the account as it was.
//!
//! Removing a user's assignment to an application, which destroys the application
//! specific profile held on that assignment with no way to put it back. Deactivating the
//! application already stops issuance, so the destructive step buys nothing.

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, Established, EstateClient, EstateRequest,
    Needed, Status,
};
use crate::connectors::{detail, short};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::Value;

pub struct Okta;

/// Okta's error body is `{"errorCode": "...", "errorSummary": "..."}`.
fn okta_error(body: &Value) -> (String, Option<String>) {
    let code = body
        .get("errorCode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let summary = body
        .get("errorSummary")
        .and_then(Value::as_str)
        .map(str::to_string);
    (code, summary)
}

/// `classify`, then the one correction Okta needs.
///
/// `E0000038` is Okta's "not allowed in the user's current status", which is what comes
/// back when the account is already suspended. The HTTP status is `403`, so `classify`
/// reads it as a permission problem and would send an operator to check permissions that
/// are fine. It is reported as an invalid request, which is deliberate and is the more
/// important half: Okta refused the call before changing anything, and `invalid_request`
/// is a reason the executor does not compensate. Compensating it would lift a suspension
/// that somebody else had put in place, which is the opposite of an off switch. The
/// step stays failed, and if the account was already suspended then stage five reads the
/// access back as gone, which is the honest pair of answers.
fn outcome_for(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Option<Outcome> {
    let base = classify(status, retry_after_ms)?;
    let (code, summary) = okta_error(body);
    let detail = {
        let mut d = detail(status, &code, summary.as_deref());
        if let Some(ms) = base.detail.retry_after_ms {
            d = d.with_retry_after_ms(ms);
        }
        d
    };
    if status == 403 && code == "E0000038" {
        return Some(Outcome::failed(Reason::InvalidRequest, detail));
    }
    Some(Outcome {
        state: base.state,
        reason: base.reason,
        detail,
    })
}

fn apps(request: &StepRequest) -> Result<String, Outcome> {
    Ok(format!("/api/v1/apps/{}", request.param("app_id")?))
}
fn users(request: &StepRequest) -> Result<String, Outcome> {
    Ok(format!("/api/v1/users/{}", request.param("user_id")?))
}
fn ai_agents(request: &StepRequest) -> Result<String, Outcome> {
    Ok(format!(
        "/workload-principals/api/v2/ai-agents/{}",
        request.param("agent_id")?
    ))
}

fn answer(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Outcome {
    match outcome_for(status, body, retry_after_ms) {
        Some(outcome) => outcome,
        None => Outcome::succeeded(Detail::code(status)),
    }
}

/// The one call each action makes. Used by `execute`, and by `compensate` with the
/// compensating action's name, so that a step and its undoing cannot drift apart: a
/// restore plan runs these same actions forward.
fn call_for(action: &str, request: &StepRequest) -> Result<EstateRequest, Outcome> {
    match action {
        "deactivate_app" => {
            apps(request).map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/deactivate")))
        }
        "activate_app" => {
            apps(request).map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/activate")))
        }
        "deactivate_ai_agent" => ai_agents(request)
            .map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/deactivate"))),
        "activate_ai_agent" => ai_agents(request)
            .map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/activate"))),
        "suspend_user" => {
            users(request).map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/suspend")))
        }
        "unsuspend_user" => {
            users(request).map(|p| EstateRequest::new("POST", format!("{p}/lifecycle/unsuspend")))
        }
        // oauthTokens=true is what also revokes the OpenID Connect tokens, which is the
        // whole point of the step. forgetDevices is sent explicitly because its default
        // differs between Okta's engines and the true value clears a user's remembered
        // second factors, which is not what an off switch is for.
        "clear_user_sessions" => users(request).map(|p| {
            EstateRequest::new("DELETE", format!("{p}/sessions"))
                .with_query("oauthTokens", true)
                .with_query("forgetDevices", false)
        }),
        "revoke_user_grants" => {
            users(request).map(|p| EstateRequest::new("DELETE", format!("{p}/grants")))
        }
        "revoke_app_tokens" => {
            apps(request).map(|p| EstateRequest::new("DELETE", format!("{p}/tokens")))
        }
        other => Err(Outcome::failed(
            Reason::InvalidRequest,
            Detail::message(format!("the Okta connector has no action called {other}")),
        )),
    }
}

fn declaration_actions() -> Vec<ActionDeclaration> {
    vec![
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.apps.manage".into(),
                    why: "Deactivates the application, which is what stops Okta issuing new tokens for it.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
                Needed {
                    permission: "okta.apps.read".into(),
                    why: "Reads the application back afterwards, which is the only thing that says whether it is inactive.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
            ],
            action: "deactivate_app".into(),
            stage: 1,
            params: vec!["app_id".into()],
            compensation: Some("activate_app".into()),
            probe: Some("read_app_status".into()),
            reach: "Stops Okta issuing new tokens for this application. An access token \
                    Okta has already issued keeps working until it expires, for up to an \
                    hour, in anything that checks the token rather than asking Okta about \
                    it, and the client credentials flow a machine identity uses issues no \
                    refresh token that could be revoked. Deactivation also drops \
                    application assignments that came from a group, and reactivation does \
                    not put those back."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.aiAgents.manage".into(),
                    why: "Deactivates an agent in an org that has Okta for AI Agents. The December run was against a free Integrator org without that feature, so nothing here has been exercised and the scope is asked for only where the agent step is used.".into(),
                    credential: None,
                    established: Established::VendorDocumentation,
                },
            ],
            action: "deactivate_ai_agent".into(),
            stage: 1,
            params: vec!["agent_id".into()],
            compensation: Some("activate_ai_agent".into()),
            probe: Some("read_ai_agent_status".into()),
            reach: "Stops this agent authenticating, in an org that has Okta for AI \
                    Agents. Where that org also routes the agent's calls through Okta's \
                    Agent Gateway, a request carrying an unexpired token is refused as \
                    well. Without the gateway it does not reach an unexpired token at \
                    all, and that token keeps working until it expires. An application the \
                    agent is bound to is deactivated with it."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.users.lifecycle.suspend".into(),
                    why: "Suspends the user, which blocks the sign-in while keeping every group and application assignment. okta.users.manage does NOT carry this: Okta puts each lifecycle operation behind its own permission, and a blanket manage looks like it covers them and does not.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
                Needed {
                    permission: "okta.users.read".into(),
                    why: "Reads the user back afterwards. A read that fails is recorded as unavailable and never counts as confirmation.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
            ],
            action: "suspend_user".into(),
            stage: 1,
            params: vec!["user_id".into()],
            compensation: Some("unsuspend_user".into()),
            probe: Some("read_user_status".into()),
            reach: "Blocks this user signing in to Okta and keeps every group and \
                    application assignment, so lifting it restores the account as it was. \
                    It does not end a session already open or a token already issued. \
                    Clear the sessions in the same plan for that."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.users.lifecycle.clearSessions".into(),
                    why: "Ends the user's sessions and revokes their refresh tokens. Okta publishes no read for this, so this step has no read-back at all.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
            ],
            action: "clear_user_sessions".into(),
            stage: 2,
            params: vec!["user_id".into()],
            compensation: None,
            probe: None,
            reach: "Ends this user's Okta sessions and revokes the OpenID Connect refresh \
                    and access tokens Okta issued to them. Okta's own words are that it \
                    does not clear the sessions a web or native application created for \
                    itself, so an application the user is signed in to stays signed in \
                    until that application ends its own session. Okta publishes no call \
                    that lists a user's sessions, so this step cannot be read back. \
                    Nothing is destroyed: the user signs in again once the freeze is \
                    lifted."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.users.manage".into(),
                    why: "Withdraws the consent grants the user gave to applications. This is the one place the broad manage permission is the right one, because a grant is part of the user record rather than a lifecycle operation.".into(),
                    credential: None,
                    established: Established::VendorDocumentation,
                },
            ],
            action: "revoke_user_grants".into(),
            stage: 2,
            params: vec!["user_id".into()],
            compensation: None,
            probe: Some("read_user_grants".into()),
            reach: "Withdraws the consent this user gave to every application, so Okta \
                    issues no new token on their behalf. It does not reach a token already \
                    issued. Nothing is destroyed: the user consents again at the next \
                    sign-in."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.apps.manage".into(),
                    why: "Activates it again. The same permission does both directions, which is why a plan that can switch off can also restore.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
                Needed {
                    permission: "okta.apps.read".into(),
                    why: "Reads the application back afterwards, which is the only thing that says whether it is inactive.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
            ],
            action: "activate_app".into(),
            stage: 1,
            params: vec!["app_id".into()],
            compensation: Some("deactivate_app".into()),
            probe: None,
            reach: "A restore action. Lets Okta issue tokens for this application again. \
                    It does not put back an application assignment that came from a group \
                    and was dropped when the application was deactivated; somebody has to \
                    reconcile those."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.aiAgents.manage".into(),
                    why: "Activates it again, in the same orgs and with the same caveat.".into(),
                    credential: None,
                    established: Established::VendorDocumentation,
                },
            ],
            action: "activate_ai_agent".into(),
            stage: 1,
            params: vec!["agent_id".into()],
            compensation: Some("deactivate_ai_agent".into()),
            probe: None,
            reach: "A restore action. Lets this agent authenticate again, in an org that \
                    has Okta for AI Agents. It creates no session and issues no token: the \
                    agent authenticates for itself. It does not put back an application \
                    assignment that was dropped when the bound application was \
                    deactivated."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.users.lifecycle.unsuspend".into(),
                    why: "Lifts the suspension, and is a separate permission again from the one that applied it.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
                Needed {
                    permission: "okta.users.read".into(),
                    why: "Reads the user back afterwards. A read that fails is recorded as unavailable and never counts as confirmation.".into(),
                    credential: None,
                    established: Established::LiveRun,
                },
            ],
            action: "unsuspend_user".into(),
            stage: 1,
            params: vec!["user_id".into()],
            compensation: Some("suspend_user".into()),
            probe: None,
            reach: "A restore action. Lets this user sign in to Okta again, with the \
                    groups and assignments the suspension kept. It does not create a \
                    session and does not issue a token: the user signs in."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
                Needed {
                    permission: "okta.apps.manage".into(),
                    why: "Revokes the tokens Okta issued for the application. Not exercised in the December run, which deactivated the application instead.".into(),
                    credential: None,
                    established: Established::VendorDocumentation,
                },
            ],
            action: "revoke_app_tokens".into(),
            stage: 2,
            params: vec!["app_id".into()],
            compensation: None,
            probe: Some("read_app_tokens".into()),
            reach: "Revokes the refresh tokens Okta issued to this application. Okta's \
                    own words are that it does not reach an access token issued without a \
                    refresh token, and the client credentials flow a machine identity uses \
                    issues exactly those, so for an agent this step usually finds nothing \
                    to revoke and reports that it found nothing."
                .into(),
        },
    ]
}

impl Connector for Okta {
    fn declaration(&self) -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.into(),
            connector: "okta/1".into(),
            estate: "okta".into(),
            display_name: "Okta".into(),
            // Changed on 27 December 2026, after `okta_against_a_real_org` passed against a
            // free Integrator org: the test application was deactivated, read back as
            // INACTIVE and activated again, the test person was suspended, read back as
            // SUSPENDED and unsuspended, and their sessions were cleared. The token behind
            // it held six permissions and no super-admin role: apps.manage, apps.read,
            // users.read, and the three lifecycle permissions suspend, unsuspend and
            // clearSessions, each of which has to be granted in its own right because
            // okta.users.manage does not carry lifecycle. So the narrow set in the reach
            // guide is the set that was proved.
            status: Status::Available,
            actions: declaration_actions(),
            restore: vec![
                "activate_app".into(),
                "activate_ai_agent".into(),
                "unsuspend_user".into(),
            ],
        }
    }

    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        let estate_request = match call_for(&request.action, request) {
            Ok(estate_request) => estate_request,
            Err(outcome) => return outcome,
        };
        match client.call(&estate_request) {
            Err(unreachable) => unreachable.outcome(),
            Ok(response) => answer(response.status, &response.body, response.retry_after_ms),
        }
    }

    fn compensate(&self, client: &dyn EstateClient, request: &StepRequest) -> Option<Outcome> {
        let action = self
            .declaration()
            .action(&request.action)
            .and_then(|a| a.compensation.clone())?;
        let estate_request = match call_for(&action, request) {
            Ok(estate_request) => estate_request,
            Err(outcome) => return Some(outcome),
        };
        Some(match client.call(&estate_request) {
            Err(unreachable) => unreachable.outcome(),
            Ok(response) => answer(response.status, &response.body, response.retry_after_ms),
        })
    }

    fn probe(&self, client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
        enum Read {
            /// The object's own `status` field reads as this value.
            Status(&'static str),
            /// The list is empty, recorded under this name.
            EmptyList(&'static str),
        }

        let built: Result<(EstateRequest, Read), Outcome> = match request.action.as_str() {
            "deactivate_app" => {
                apps(request).map(|p| (EstateRequest::new("GET", p), Read::Status("INACTIVE")))
            }
            "deactivate_ai_agent" => {
                ai_agents(request).map(|p| (EstateRequest::new("GET", p), Read::Status("INACTIVE")))
            }
            "suspend_user" => {
                users(request).map(|p| (EstateRequest::new("GET", p), Read::Status("SUSPENDED")))
            }
            "revoke_user_grants" => users(request).map(|p| {
                (
                    EstateRequest::new("GET", format!("{p}/grants")),
                    Read::EmptyList("grants"),
                )
            }),
            "revoke_app_tokens" => apps(request).map(|p| {
                (
                    EstateRequest::new("GET", format!("{p}/tokens")),
                    Read::EmptyList("refresh_tokens"),
                )
            }),
            "clear_user_sessions" => {
                return ProbeOutcome::new(ProbeState::NotSupported).with_detail(Detail::message(
                    "Okta publishes no call that lists a user's sessions, so Okta's answer \
                     to the revocation is the only record there is",
                ))
            }
            other => {
                return ProbeOutcome::new(ProbeState::NotSupported).with_detail(Detail::message(
                    format!("no read-back is declared for {other}"),
                ))
            }
        };

        let (estate_request, read) = match built {
            Ok(pair) => pair,
            Err(outcome) => {
                return ProbeOutcome::new(ProbeState::Unavailable).with_detail(outcome.detail)
            }
        };

        let response = match client.call(&estate_request) {
            Ok(response) => response,
            Err(unreachable) => {
                return ProbeOutcome::new(ProbeState::Unavailable)
                    .with_detail(Detail::message(short(&unreachable.message)))
            }
        };

        // A target Okta no longer holds has no access in Okta, and that is the honest
        // answer to the only question a probe asks.
        if response.status == 404 {
            return ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "present", false);
        }
        if !(200..300).contains(&response.status) {
            let (code, summary) = okta_error(&response.body);
            return ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail(
                response.status,
                &code,
                summary.as_deref(),
            ));
        }

        match read {
            Read::Status(expected) => {
                let status = response
                    .body
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let state = if status == expected {
                    ProbeState::ConfirmedAbsent
                } else {
                    ProbeState::StillPresent
                };
                ProbeOutcome::observing(state, "status", status)
            }
            Read::EmptyList(name) => match response.body.as_array().map(Vec::len) {
                Some(0) => ProbeOutcome::observing(ProbeState::ConfirmedAbsent, name, 0),
                Some(n) => ProbeOutcome::observing(ProbeState::StillPresent, name, n),
                None => ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                    Detail::code(response.status)
                        .with_message("Okta's answer was not the list this read expects"),
                ),
            },
        }
    }
}
