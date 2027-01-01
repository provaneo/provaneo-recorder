//! Microsoft Entra ID, over Microsoft Graph v1.0.
//!
//! Checked against the Microsoft Graph and Entra documentation on 25 December 2026.
//! Every call here is `v1.0`; nothing in this connector depends on `beta`.
//!
//! ## The two findings that shaped it
//!
//! **There is no session revocation for a workload identity.** `revokeSignInSessions`
//! exists for a user and for nothing else. The documented lever for a service principal
//! is `accountEnabled`, and that is what this connector uses: it stops new tokens, it is
//! one call, and it is the only change that Entra's continuous access evaluation treats
//! as a critical event for a workload.
//!
//! **A managed identity cannot be switched off through Graph.** Microsoft's own words are
//! that a managed identity's service principal "can be granted access and permissions,
//! but can't be updated or modified directly", and continuous access evaluation for
//! workloads excludes managed identities outright. A managed identity is switched off at
//! the Azure resource it is attached to, which is outside this connector and outside
//! Graph. The connector does not pretend otherwise: a step aimed at one is refused by
//! Entra and reported as refused.
//!
//! ## What is deliberately absent
//!
//! Removing a client secret, with `removePassword`. Entra cannot restore a removed
//! secret, only issue a different one that somebody then has to redistribute, and
//! `accountEnabled` already stops every token. Key credentials are worse: `addKey` needs
//! a proof signed with one of the application's own private keys, which a third party
//! does not have, so a connector that removed a key could never put it back at all.
//!
//! Removing app role assignments and deleting delegated permission grants. Both destroy
//! the only record of what was granted, and a connector cannot put back what it did not
//! write down. `AppRoleAssignment.ReadWrite.All`, which the first needs, would also let
//! this connector grant itself any application permission in the tenant, which is not a
//! permission an off switch should hold.
//!
//! ## How fast it takes effect
//!
//! Disabling stops Entra issuing the next token. A token already issued keeps working
//! until it expires. Entra's default access token lifetime is randomised between 60 and
//! 90 minutes, a tenant policy can change it, and a managed identity's token is cached by
//! the Azure infrastructure for about 24 hours with no way to force a refresh. Continuous
//! access evaluation can cut that to within about 15 minutes, and for a workload identity
//! only for a single-tenant service principal calling Microsoft Graph, which is a narrow
//! case. The reach sentences say this rather than implying it is instant.

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, EstateClient, EstateRequest, Status,
};
use crate::connectors::{detail, rfc3339_to_unix, short};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::{json, Value};

pub struct Entra;

/// Graph's error body is `{"error": {"code": "...", "message": "..."}}`.
fn graph_error(body: &Value) -> (String, Option<String>) {
    let error = body.get("error");
    let code = error
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(str::to_string);
    (code, message)
}

fn outcome_for(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Option<Outcome> {
    let base = classify(status, retry_after_ms)?;
    let (code, message) = graph_error(body);
    let mut detail = detail(status, &code, message.as_deref());
    if let Some(ms) = base.detail.retry_after_ms {
        detail = detail.with_retry_after_ms(ms);
    }
    Some(Outcome {
        state: base.state,
        reason: base.reason,
        detail,
    })
}

fn answer(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Outcome {
    match outcome_for(status, body, retry_after_ms) {
        Some(outcome) => outcome,
        None => Outcome::succeeded(Detail::code(status)),
    }
}

fn service_principals(request: &StepRequest) -> Result<String, Outcome> {
    Ok(format!(
        "/servicePrincipals/{}",
        request.param("service_principal_id")?
    ))
}
fn users(request: &StepRequest) -> Result<String, Outcome> {
    Ok(format!("/users/{}", request.param("user_id")?))
}

fn set_account_enabled(path: String, enabled: bool) -> EstateRequest {
    EstateRequest::new("PATCH", path).with_body(json!({ "accountEnabled": enabled }))
}

/// The one call each action makes. Used by `execute`, and by `compensate` with the
/// compensating action's name, so that a step and its undoing cannot drift apart: a
/// restore plan runs these same actions forward.
fn call_for(action: &str, request: &StepRequest) -> Result<EstateRequest, Outcome> {
    match action {
        "disable_service_principal" => {
            service_principals(request).map(|p| set_account_enabled(p, false))
        }
        "enable_service_principal" => {
            service_principals(request).map(|p| set_account_enabled(p, true))
        }
        "disable_user_account" => users(request).map(|p| set_account_enabled(p, false)),
        "enable_user_account" => users(request).map(|p| set_account_enabled(p, true)),
        // The cutoff is in the signed plan rather than read from a clock here, so that
        // what the probe later compares against is a fact an auditor can check.
        "revoke_user_sessions" => request.param("session_cutoff").and_then(|_| {
            users(request).map(|p| EstateRequest::new("POST", format!("{p}/revokeSignInSessions")))
        }),
        other => Err(Outcome::failed(
            Reason::InvalidRequest,
            Detail::message(format!("the Entra connector has no action called {other}")),
        )),
    }
}

fn declaration_actions() -> Vec<ActionDeclaration> {
    vec![
        ActionDeclaration {
            needs: Vec::new(),
            action: "disable_service_principal".into(),
            stage: 1,
            params: vec!["service_principal_id".into()],
            compensation: Some("enable_service_principal".into()),
            probe: Some("read_service_principal".into()),
            reach: "Stops Entra issuing new tokens to this workload identity, and is the \
                    one change Entra treats as a critical event for a workload. A token \
                    already issued keeps working until it expires, which is 60 to 90 \
                    minutes by default and whatever a tenant policy says otherwise. \
                    Continuous access evaluation can cut that to within about 15 minutes, \
                    and only for a single-tenant service principal calling Microsoft \
                    Graph. It does not reach a token minted by a downstream system, and \
                    it cannot be used on a managed identity at all, because Microsoft \
                    does not allow a managed identity's service principal to be changed \
                    through Graph."
                .into(),
        },
        ActionDeclaration {
            needs: Vec::new(),
            action: "disable_user_account".into(),
            stage: 1,
            params: vec!["user_id".into()],
            compensation: Some("enable_user_account".into()),
            probe: Some("read_user_account".into()),
            reach: "Stops this user signing in and stops Entra issuing new tokens for \
                    them. It does not reach a token already issued, which keeps working \
                    until it expires. The account, its groups and its assignments are \
                    untouched, so enabling it again restores it as it was."
                .into(),
        },
        ActionDeclaration {
            needs: Vec::new(),
            action: "enable_service_principal".into(),
            stage: 1,
            params: vec!["service_principal_id".into()],
            compensation: Some("disable_service_principal".into()),
            probe: None,
            reach: "A restore action. Lets Entra issue tokens to this workload identity \
                    again. It does not grant anything back: any assignment or consent \
                    that was removed separately stays removed."
                .into(),
        },
        ActionDeclaration {
            needs: Vec::new(),
            action: "enable_user_account".into(),
            stage: 1,
            params: vec!["user_id".into()],
            compensation: Some("disable_user_account".into()),
            probe: None,
            reach: "A restore action. Lets this user sign in again, with the groups and \
                    assignments the account kept while it was disabled. It does not \
                    create a session: the user signs in."
                .into(),
        },
        ActionDeclaration {
            needs: Vec::new(),
            action: "revoke_user_sessions".into(),
            stage: 2,
            params: vec!["user_id".into(), "session_cutoff".into()],
            compensation: None,
            probe: Some("read_user_session_validity".into()),
            reach: "Invalidates the refresh tokens Entra issued to every application for \
                    this user, and their browser session cookies, by moving the timestamp \
                    from which their sessions count as valid. Microsoft notes a delay of a \
                    few minutes. It does not invalidate an access token already issued, \
                    except at a service that acts on continuous access evaluation, and \
                    Microsoft's own words are that Entra cannot revoke a session token an \
                    application issued for itself. It does not reach an external user's \
                    sessions. Nothing is destroyed: the user signs in again once the \
                    freeze is lifted."
                .into(),
        },
    ]
}

impl Connector for Entra {
    fn declaration(&self) -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.into(),
            connector: "entra/1".into(),
            estate: "entra".into(),
            display_name: "Microsoft Entra ID".into(),
            // Stays here until the live test has passed against a real Entra tenant.
            status: Status::ComingSoon,
            actions: declaration_actions(),
            restore: vec![
                "enable_service_principal".into(),
                "enable_user_account".into(),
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
            /// `accountEnabled` reads as false.
            Disabled,
            /// `signInSessionsValidFromDateTime` has moved to at or after the cutoff the
            /// plan named.
            SessionsValidFrom(String),
        }

        let built: Result<(EstateRequest, Read), Outcome> = match request.action.as_str() {
            "disable_service_principal" => service_principals(request).map(|p| {
                (
                    EstateRequest::new("GET", p).with_query("$select", "id,accountEnabled"),
                    Read::Disabled,
                )
            }),
            "disable_user_account" => users(request).map(|p| {
                (
                    EstateRequest::new("GET", p).with_query("$select", "id,accountEnabled"),
                    Read::Disabled,
                )
            }),
            "revoke_user_sessions" => request.param("session_cutoff").and_then(|cutoff| {
                let cutoff = cutoff.to_string();
                users(request).map(|p| {
                    (
                        EstateRequest::new("GET", p)
                            .with_query("$select", "id,signInSessionsValidFromDateTime"),
                        Read::SessionsValidFrom(cutoff),
                    )
                })
            }),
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

        if response.status == 404 {
            return ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "present", false);
        }
        if !(200..300).contains(&response.status) {
            let (code, message) = graph_error(&response.body);
            return ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail(
                response.status,
                &code,
                message.as_deref(),
            ));
        }

        match read {
            Read::Disabled => match response.body.get("accountEnabled").and_then(Value::as_bool) {
                Some(false) => {
                    ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "account_enabled", false)
                }
                Some(true) => {
                    ProbeOutcome::observing(ProbeState::StillPresent, "account_enabled", true)
                }
                None => ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                    Detail::code(response.status)
                        .with_message("Graph's answer did not carry accountEnabled"),
                ),
            },
            Read::SessionsValidFrom(cutoff) => {
                let observed = response
                    .body
                    .get("signInSessionsValidFromDateTime")
                    .and_then(Value::as_str);
                let Some(observed) = observed else {
                    return ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                        Detail::code(response.status).with_message(
                            "Graph's answer did not carry signInSessionsValidFromDateTime",
                        ),
                    );
                };
                // Compared as instants and not as strings, because Graph answers this
                // field both with and without fractional seconds and a text comparison
                // would read the same moment as two different ones.
                let (Some(seen), Some(wanted)) =
                    (rfc3339_to_unix(observed), rfc3339_to_unix(&cutoff))
                else {
                    return ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                        Detail::code(response.status).with_message(
                            "one of the two timestamps this read compares could not be read",
                        ),
                    );
                };
                let state = if seen >= wanted {
                    ProbeState::ConfirmedAbsent
                } else {
                    ProbeState::StillPresent
                };
                ProbeOutcome::observing(state, "sign_in_sessions_valid_from", observed)
            }
        }
    }
}
