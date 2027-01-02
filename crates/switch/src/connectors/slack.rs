//! Withdrawing one agent's access from Slack.
//!
//! Slack is the estate where the gap between withdrawing access and undoing harm is widest, so
//! this connector is written to keep the two apart in everything it reports. Revoking a bot
//! token stops the agent acting; it retracts nothing the agent already posted, and Slack offers
//! no call that puts the bot user and its channel memberships back. `SLACK-REACH.md` says that
//! in plain words for a buyer, and every `reach` sentence in the declaration below says it again
//! at the point where a receipt will quote it.
//!
//! Three decisions here are worth stating rather than leaving to be inferred.
//!
//! The PRD places Slack at stage 4, `withdraw_application_access`, and most of these actions do
//! belong there: a token revocation, an app uninstall and an admin uninstall all take away
//! access that already exists. `restrict_app_install` does not. The Slack reference is explicit
//! that restricting an app "does not remove existing installations of the app, it only prevents
//! future installation", which is stage 1, `freeze_issuance`, exactly. It is declared at stage 1
//! so that it runs before anything is taken away, which is the only ordering in which stopping
//! a reinstall is worth anything, and it is the one Slack action this connector can undo. The
//! undo is `admin.apps.clearResolution` and not `admin.apps.approve`: approving an app grants it
//! a standing it may never have had, while clearing the resolution removes the decision this
//! connector made and leaves the org's own install policy to decide, which is the only honest
//! reading of "put it back".
//!
//! Every call reads `ok` before anything else. Slack answers an outright refusal with HTTP 200
//! and `{"ok": false, "error": "..."}`, so a connector that trusted the status line would report
//! a withdrawal that never happened on every permission error a customer has. [`reason_for`]
//! holds the whole mapping from Slack's error string to the nine reasons, and is tested on its
//! own rather than only through the recorded cases. [`classify`] is still routed through, for
//! the statuses Slack does use on its own, so a 429 means here what it means in five other
//! estates.
//!
//! Slack needs more than one credential, and says which one it needs on every call rather than
//! reaching for the strongest. `auth.revoke` and `auth.test` take the agent's own bot token.
//! The four admin methods take an Enterprise org administrator's user token. `apps.uninstall`
//! takes the app's client identity, which is a third thing again. A connector that asked for the
//! administrator's token where the bot's would do would be asking a customer for more than the
//! job needs, and the recorded cases prove which one each call asked for.

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, Established, EstateClient, EstateRequest,
    Needed, Status,
};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::{json, Map, Value};

/// The names this connector gives the estate's credentials. The client is handed one of these
/// on every call and looks it up in the operator's own settings file, where they are the keys
/// under `[slack]` in `examples/switch-connectors.example.toml`, read through
/// `PROVANEO_SWITCH_SETTINGS`. A drift between the two is somebody filling in a field nothing
/// reads.
pub mod credential {
    /// The agent app's own bot token. Revoking it and testing it need no scope at all.
    pub const BOT: &str = "bot";
    /// An Enterprise Grid org administrator's user token, for the four admin methods.
    pub const ADMIN: &str = "admin";
    /// The app's client identity, which `apps.uninstall` requires in place of a bearer token.
    /// See the note on [`uninstall_app`].
    pub const APP_CLIENT: &str = "app_client";
}

pub struct Slack;

impl Slack {
    pub fn new() -> Self {
        Self
    }
}

impl Default for Slack {
    fn default() -> Self {
        Self::new()
    }
}

/// What Slack said, once `ok` has been read.
///
/// The four arms are the four things that can happen to a request, and they stay separate all
/// the way to the step result: Slack applied it, Slack refused it in its own words, the
/// transport refused it before Slack read it, or nothing came back. The contract asks for the
/// last of those to be distinguishable from the others, and the only way to keep that straight
/// is to never let a refusal be constructed from a status code.
enum Answer {
    Applied(Value),
    Refused {
        error: String,
        retry_after_ms: Option<u64>,
    },
    /// A status outside 2xx, already mapped by [`classify`]. Slack uses these rarely, and when
    /// it does the body is often not JSON at all, so the status is the whole of the answer.
    Status(Outcome),
    Unreachable(Outcome),
}

/// Makes the call and reads `ok`, for every method without exception.
fn ask(client: &dyn EstateClient, request: &EstateRequest) -> Answer {
    let response = match client.call(request) {
        Ok(r) => r,
        Err(e) => return Answer::Unreachable(e.outcome()),
    };
    if let Some(outcome) = classify(response.status, response.retry_after_ms) {
        return Answer::Status(outcome);
    }
    if response.body.get("ok").and_then(Value::as_bool) == Some(true) {
        return Answer::Applied(response.body);
    }
    // A 2xx whose body carries no `ok` at all is not a success either. Slack puts `ok` on every
    // method's answer, so its absence means something other than Slack answered, and the error
    // string below keeps that distinguishable from a refusal Slack can be quoted on.
    let error = response
        .body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("ok_false_without_error")
        .to_string();
    let retry_after_ms = response.retry_after_ms;
    Answer::Refused {
        error,
        retry_after_ms,
    }
}

/// A refusal, as an outcome. `detail.code` carries Slack's own error string rather than the
/// HTTP status, because the status is 200 on nearly every refusal and the string is the only
/// part of the answer that says anything.
fn refused(method: &str, error: &str, retry_after_ms: Option<u64>) -> Outcome {
    let mut detail = Detail::code(error).with_message(method);
    if let Some(ms) = retry_after_ms {
        detail = detail.with_retry_after_ms(ms);
    }
    let reason = reason_for(error);
    match reason {
        // Nothing was there to withdraw, so nothing was withdrawn and nothing was attempted
        // against it. The contract is firm that this is a skip and not a quiet success.
        Reason::TargetAbsent => Outcome::skipped(reason, detail),
        _ => Outcome::failed(reason, detail),
    }
}

fn invalid(code: &str, message: &str) -> Outcome {
    Outcome::failed(
        Reason::InvalidRequest,
        Detail::code(code).with_message(message),
    )
}

/// Every call this connector makes is a POST to a Slack Web API method, and the method name is
/// the path. The client adds the host and whichever credential is named here.
fn post(method: &str, credential: &str) -> EstateRequest {
    EstateRequest::new("POST", format!("/api/{method}")).with_credential(credential)
}

/// An optional identifier from the plan. [`StepRequest::param`] is the required form; this is
/// the same read where absence is one of the answers rather than a failure on its own.
fn optional(request: &StepRequest, name: &str) -> Option<String> {
    request
        .params
        .get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// `app_id` plus exactly one of `team_id` or `enterprise_id`, which is the shape every admin
/// apps method takes. Slack rejects both together and rejects neither, so the check happens
/// here and the step fails without a call rather than spending a Tier 1 or Tier 2 request on a
/// request we already know Slack will refuse.
fn app_scope(request: &StepRequest, team_key: &str) -> Result<Map<String, Value>, Outcome> {
    let Some(app_id) = optional(request, "app_id") else {
        return Err(invalid("missing_argument", "the step carries no app_id"));
    };
    let team = optional(request, team_key);
    let enterprise = optional(request, "enterprise_id");
    let (key, value) = match (team, enterprise) {
        (Some(t), None) => (team_key.to_string(), t),
        (None, Some(e)) => ("enterprise_id".to_string(), e),
        (Some(_), Some(_)) => {
            return Err(invalid(
                "too_many_teams",
                &format!("the step carries both {team_key} and enterprise_id"),
            ))
        }
        (None, None) => {
            return Err(invalid(
                "specify_enterprise_or_teams",
                &format!("the step carries neither {team_key} nor enterprise_id"),
            ))
        }
    };
    let mut body = Map::new();
    body.insert("app_id".to_string(), Value::String(app_id));
    body.insert(key, Value::String(value));
    Ok(body)
}

impl Connector for Slack {
    fn declaration(&self) -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.into(),
            connector: "slack/1".into(),
            estate: "slack".into(),
            display_name: "Slack".into(),
            // Changed on 27 December 2026, after
            // `slack_revokes_a_real_bot_token_and_a_second_revoke_finds_nothing` passed against
            // a throwaway free workspace: the token read back as still present, `auth.revoke`
            // withdrew it, the read-back saw Slack reject it as `account_inactive`, and a second
            // revocation was reported skipped with `target_absent` rather than as a second
            // success. That is `SLACK-LIVE-TEST.md` steps 9 to 14.
            //
            // What that run did NOT exercise, because a reader is owed the difference.
            // `uninstall_app` needs a live token and the revocation above kills the only one a
            // single app has, so it stays proved by recorded cases alone. So do
            // `restrict_app_install`, `clear_app_resolution`, `admin_uninstall_app` and
            // `reset_user_sessions`, all four of which need an Enterprise Grid org.
            status: Status::Available,
            actions: vec![
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "admin.apps:write".into(),
                        why: "Calls admin.apps.restrict, which Slack publishes as an org administrator method. Nobody here has run it: this connector has never been pointed at an Enterprise Grid org.".into(),
                        credential: Some("admin".into()),
                        established: Established::VendorDocumentation,
                    },
                    ],
                    action: "restrict_app_install".into(),
                    stage: 1,
                    params: vec!["app_id".into(), "team_id".into(), "enterprise_id".into()],
                    compensation: Some("clear_app_resolution".into()),
                    probe: Some("read_app_restriction".into()),
                    reach: "Stops this app being installed again on the named workspace or across the org, and voids a workspace approval it already had. Does not remove the installation that is already there, does not revoke a token, and does not stop the agent acting until a later stage takes its token away. Enterprise plan only.".into(),
                },
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "admin.apps:write".into(),
                        why: "Calls admin.apps.clearResolution with the same administrator token, and is the undo for the restriction above.".into(),
                        credential: Some("admin".into()),
                        established: Established::VendorDocumentation,
                    },
                    ],
                    action: "clear_app_resolution".into(),
                    stage: 1,
                    params: vec!["app_id".into(), "team_id".into(), "enterprise_id".into()],
                    compensation: Some("restrict_app_install".into()),
                    probe: Some("read_app_restriction".into()),
                    reach: "Lifts a restriction this connector applied, so the app may be installed again under whatever the org's normal install policy is. Does not restore an explicit approval the app held before it was restricted, does not reinstall the app, and cannot bring back a token or a bot user that a later stage revoked. Enterprise plan only.".into(),
                },
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "admin.users:write".into(),
                        why: "Calls admin.users.session.reset. The read-back also reads admin.users.session.list, which Slack puts behind admin.users:read.".into(),
                        credential: Some("admin".into()),
                        established: Established::VendorDocumentation,
                    },
                        Needed {
                        permission: "admin.users:read".into(),
                        why: "Lists the member's sessions afterwards, which is the only read that says whether they were signed out.".into(),
                        credential: Some("admin".into()),
                        established: Established::VendorDocumentation,
                    },
                    ],
                    action: "reset_user_sessions".into(),
                    stage: 2,
                    // team_id is here because the read-back needs it. Slack's session list
                    // refuses a user id without the workspace it belongs to, so a plan that
                    // named only the member would reset the sessions and then be unable to read
                    // anything back about them.
                    params: vec!["slack_user_id".into(), "team_id".into()],
                    compensation: None,
                    probe: Some("read_user_sessions".into()),
                    reach: "Signs the named member account out of Slack everywhere, on every device, which is the only thing that reaches an agent running as a person rather than as an app. Does not apply to a bot user, which Slack refuses outright, does not revoke an API token, and cannot be undone: the person signs in again themselves. Enterprise plan only.".into(),
                },
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "no scope at all".into(),
                        why: "auth.revoke and the auth.test read-back both work with the agent app's own bot token and need nothing granted on it. Run against a real workspace on 27 December: the token was revoked, read back as dead, and a second revocation came back as a target already absent.".into(),
                        credential: Some("bot".into()),
                        established: Established::LiveRun,
                    },
                    ],
                    action: "revoke_bot_token".into(),
                    stage: 4,
                    params: vec![],
                    compensation: None,
                    probe: Some("read_token".into()),
                    reach: "Kills the one token this runner holds, which stops the agent calling Slack, deactivates its bot user and drops that bot user out of every channel it was in. Does not retract a message, a file or a reaction the agent already sent, does not uninstall the app, and cannot be undone by any Slack API: a person reinstalls the app in the workspace and re-adds the bot to its channels by hand.".into(),
                },
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "the app's client id and client secret".into(),
                        why: "apps.uninstall is the one method Slack requires the token, the client id and the client secret together for. No scope is granted on top. Not exercised: one app holds one token, so this cannot be proved in the same run as the revocation above.".into(),
                        credential: Some("app_client".into()),
                        established: Established::VendorDocumentation,
                    },
                    ],
                    action: "uninstall_app".into(),
                    stage: 4,
                    params: vec![],
                    compensation: None,
                    probe: Some("read_token".into()),
                    reach: "Uninstalls the app from the one workspace this runner is configured for and kills every token issued for that installation, not only the one we hold. Does not retract anything the agent already sent, does not reach other workspaces in an org, does not reach data a third party already copied out of Slack, and cannot be undone by any Slack API: a person installs the app again through OAuth.".into(),
                },
                ActionDeclaration {
                    needs: vec![
                        Needed {
                        permission: "admin.apps:write".into(),
                        why: "Calls admin.apps.uninstall with an org administrator token rather than the app's own, which is what lets it remove an app whose token is already gone. Not exercised, for the same reason as the restriction methods.".into(),
                        credential: Some("admin".into()),
                        established: Established::VendorDocumentation,
                    },
                    ],
                    action: "admin_uninstall_app".into(),
                    stage: 4,
                    params: vec!["app_id".into(), "team_ids".into(), "enterprise_id".into()],
                    compensation: None,
                    probe: Some("read_token".into()),
                    reach: "Removes the app from the named workspaces, or from the whole org, without needing the app's own token. Does not retract anything the agent already sent, does not stop a person installing it again unless the app is also restricted, and Slack states plainly that it cannot be undone: every workspace that needs the app back is reinstalled by hand.".into(),
                },
            ],
            restore: vec!["clear_app_resolution".into()],
        }
    }

    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        match request.action.as_str() {
            "revoke_bot_token" => revoke_bot_token(client),
            "uninstall_app" => uninstall_app(client),
            "admin_uninstall_app" => admin_uninstall_app(client, request),
            "restrict_app_install" => resolution(client, request, "admin.apps.restrict"),
            "clear_app_resolution" => resolution(client, request, "admin.apps.clearResolution"),
            "reset_user_sessions" => reset_user_sessions(client, request),
            other => invalid("unknown_action", other),
        }
    }

    /// Slack offers one undo and six actions that have none, and this method is where that is
    /// stated rather than described. `restrict_app_install` is cleared with
    /// `admin.apps.clearResolution`; clearing a resolution is put back by restricting again.
    /// Everything else returns `None`, which the executor records as `not_declared`, because no
    /// Slack API puts a revoked token, an uninstalled app or a signed-out member back.
    fn compensate(&self, client: &dyn EstateClient, request: &StepRequest) -> Option<Outcome> {
        match request.action.as_str() {
            "restrict_app_install" => {
                Some(resolution(client, request, "admin.apps.clearResolution"))
            }
            "clear_app_resolution" => Some(resolution(client, request, "admin.apps.restrict")),
            _ => None,
        }
    }

    /// The read-back for whichever action was taken. Slack honestly has three, because the
    /// three things this connector withdraws are read back three different ways: a token with
    /// `auth.test`, an install restriction with the org's restricted-apps list, and a member's
    /// sign-ins with the session list. Dispatching on the action the step took is what lets all
    /// three be declared and all three be true.
    fn probe(&self, client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
        match request.action.as_str() {
            "revoke_bot_token" | "uninstall_app" | "admin_uninstall_app" => read_token(client),
            "restrict_app_install" | "clear_app_resolution" => {
                read_app_restriction(client, request)
            }
            "reset_user_sessions" => read_user_sessions(client, request),
            // A probe this version does not have is not a soft confirmation of anything.
            other => ProbeOutcome::new(ProbeState::NotSupported)
                .with_detail(Detail::code("unknown_probe").with_message(other)),
        }
    }
}

fn unavailable(code: &str, method: &str) -> ProbeOutcome {
    ProbeOutcome::new(ProbeState::Unavailable).with_detail(Detail::code(code).with_message(method))
}

/// A read-back that could not be made because the estate did not answer or answered with a
/// status. Whatever the reason, nothing was read, and nothing read is never a confirmation.
fn unreadable(outcome: &Outcome, method: &str) -> ProbeOutcome {
    let mut detail = outcome.detail.clone();
    if detail.message.is_none() {
        detail = detail.with_message(method);
    }
    ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail)
}

fn revoke_bot_token(client: &dyn EstateClient) -> Outcome {
    let method = "auth.revoke";
    match ask(client, &post(method, credential::BOT)) {
        Answer::Applied(body) => {
            // Slack answers `ok` with `revoked` beside it, and the two can disagree. Reporting
            // the step as succeeded on `ok` alone would be claiming an effect Slack declined to
            // confirm, which is the one thing a result may never do.
            if body.get("revoked").and_then(Value::as_bool) == Some(true) {
                Outcome::succeeded(Detail::code("ok").with_message(method))
            } else {
                Outcome::failed(
                    Reason::Internal,
                    Detail::code("revoked_false").with_message(
                        "auth.revoke answered ok with revoked false, so the token was not withdrawn",
                    ),
                )
            }
        }
        Answer::Refused {
            error,
            retry_after_ms,
        } => refused(method, &error, retry_after_ms),
        Answer::Status(outcome) | Answer::Unreachable(outcome) => outcome,
    }
}

/// `apps.uninstall` is the one method here whose arguments are all credentials.
///
/// Slack requires the token, the app's client id and the app's client secret together, and all
/// three belong to the half that holds credentials. There is nothing left for a connector to
/// send, so the request carries no body at all and names the credential `app_client`. The
/// client must add `client_id` and `client_secret` for this method, or Slack answers
/// `bad_client_secret` and the failure reads like a connector defect.
fn uninstall_app(client: &dyn EstateClient) -> Outcome {
    let method = "apps.uninstall";
    match ask(client, &post(method, credential::APP_CLIENT)) {
        Answer::Applied(_) => Outcome::succeeded(Detail::code("ok").with_message(method)),
        Answer::Refused {
            error,
            retry_after_ms,
        } => refused(method, &error, retry_after_ms),
        Answer::Status(outcome) | Answer::Unreachable(outcome) => outcome,
    }
}

fn admin_uninstall_app(client: &dyn EstateClient, request: &StepRequest) -> Outcome {
    let body = match app_scope(request, "team_ids") {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let method = "admin.apps.uninstall";
    let call = post(method, credential::ADMIN).with_body(Value::Object(body));
    match ask(client, &call) {
        Answer::Applied(_) => Outcome::succeeded(Detail::code("ok").with_message(method)),
        Answer::Refused {
            error,
            retry_after_ms,
        } => refused(method, &error, retry_after_ms),
        Answer::Status(outcome) | Answer::Unreachable(outcome) => outcome,
    }
}

/// `admin.apps.restrict` and `admin.apps.clearResolution` take the same arguments and answer the
/// same way, so they share one body. They are the compensating pair, and keeping them in one
/// place is how a reader can see that the undo really is the same call in reverse.
fn resolution(client: &dyn EstateClient, request: &StepRequest, method: &str) -> Outcome {
    let body = match app_scope(request, "team_id") {
        Ok(body) => body,
        Err(outcome) => return outcome,
    };
    let call = post(method, credential::ADMIN).with_body(Value::Object(body));
    match ask(client, &call) {
        Answer::Applied(_) => Outcome::succeeded(Detail::code("ok").with_message(method)),
        Answer::Refused {
            error,
            retry_after_ms,
        } => refused(method, &error, retry_after_ms),
        Answer::Status(outcome) | Answer::Unreachable(outcome) => outcome,
    }
}

fn reset_user_sessions(client: &dyn EstateClient, request: &StepRequest) -> Outcome {
    let user_id = match request.param("slack_user_id") {
        Ok(id) => id.to_string(),
        Err(outcome) => return outcome,
    };
    let method = "admin.users.session.reset";
    let call = post(method, credential::ADMIN).with_body(json!({ "user_id": user_id }));
    match ask(client, &call) {
        Answer::Applied(_) => Outcome::succeeded(Detail::code("ok").with_message(method)),
        Answer::Refused {
            error,
            retry_after_ms,
        } => refused(method, &error, retry_after_ms),
        Answer::Status(outcome) | Answer::Unreachable(outcome) => outcome,
    }
}

/// The read-back for a token: `auth.test`, which needs no scope and works on whatever token it
/// is given.
///
/// Only four errors mean the token is dead. Every other unhappy answer is Slack declining to
/// say, so the read is `Unavailable`. The asymmetry is the whole point of the probe: a token
/// that still works is `StillPresent` and must never be written up as a confirmation, because
/// that is precisely the case where the withdrawal did not take.
fn read_token(client: &dyn EstateClient) -> ProbeOutcome {
    let method = "auth.test";
    match ask(client, &post(method, credential::BOT)) {
        Answer::Applied(body) => {
            let mut observed = Map::new();
            observed.insert("token".into(), Value::String("accepted".into()));
            for field in ["team_id", "user_id", "bot_id", "enterprise_id"] {
                if let Some(value) = body.get(field) {
                    observed.insert(field.into(), value.clone());
                }
            }
            ProbeOutcome {
                state: ProbeState::StillPresent,
                observed,
                detail: Detail::code("ok").with_message(method),
            }
        }
        Answer::Refused {
            error,
            retry_after_ms,
        } => {
            if is_dead_token(&error) {
                let mut observed = Map::new();
                observed.insert("token".into(), Value::String("rejected".into()));
                observed.insert("error".into(), Value::String(error.clone()));
                ProbeOutcome {
                    state: ProbeState::ConfirmedAbsent,
                    observed,
                    detail: Detail::code(&error).with_message(method),
                }
            } else {
                let mut detail = Detail::code(&error).with_message(method);
                if let Some(ms) = retry_after_ms {
                    detail = detail.with_retry_after_ms(ms);
                }
                ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail)
            }
        }
        Answer::Status(outcome) | Answer::Unreachable(outcome) => unreadable(&outcome, method),
    }
}

/// The read-back for a restriction, and the one read-back here that needs no token belonging to
/// the app it is asking about.
///
/// `admin.apps.restricted.list` takes no app id, so the only way to answer about one app is to
/// page the list and look. The paging is followed to the end before concluding the app is not
/// restricted, because stopping at the first page would report a restriction as absent on any
/// org with more than a page of restricted apps.
fn read_app_restriction(client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
    let method = "admin.apps.restricted.list";
    let scope = match app_scope(request, "team_id") {
        Ok(scope) => scope,
        // Without the identifiers there is nothing to read, and a read that was not made is
        // unavailable rather than absent.
        Err(outcome) => {
            let code = outcome
                .detail
                .code
                .unwrap_or_else(|| "missing_argument".into());
            return unavailable(&code, method);
        }
    };
    let wanted = scope
        .get("app_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut cursor = String::new();
    loop {
        let mut body: Map<String, Value> = scope
            .iter()
            .filter(|(k, _)| k.as_str() != "app_id")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        body.insert("limit".into(), Value::from(1000));
        if !cursor.is_empty() {
            body.insert("cursor".into(), Value::String(cursor.clone()));
        }
        let call = post(method, credential::ADMIN).with_body(Value::Object(body));
        match ask(client, &call) {
            Answer::Applied(answer) => {
                let found = answer
                    .get("restricted_apps")
                    .and_then(Value::as_array)
                    .is_some_and(|apps| {
                        apps.iter().any(|entry| {
                            entry
                                .get("app")
                                .and_then(|a| a.get("id"))
                                .and_then(Value::as_str)
                                == Some(wanted.as_str())
                        })
                    });
                if found {
                    let mut observed = Map::new();
                    observed.insert("app_id".into(), Value::String(wanted));
                    observed.insert("install".into(), Value::String("restricted".into()));
                    return ProbeOutcome {
                        state: ProbeState::ConfirmedAbsent,
                        observed,
                        detail: Detail::code("ok").with_message(method),
                    };
                }
                let next = answer
                    .get("response_metadata")
                    .and_then(|m| m.get("next_cursor"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if next.is_empty() {
                    let mut observed = Map::new();
                    observed.insert("app_id".into(), Value::String(wanted));
                    observed.insert("install".into(), Value::String("not_restricted".into()));
                    return ProbeOutcome {
                        state: ProbeState::StillPresent,
                        observed,
                        detail: Detail::code("ok").with_message(method),
                    };
                }
                cursor = next;
            }
            Answer::Refused {
                error,
                retry_after_ms,
            } => {
                let mut detail = Detail::code(&error).with_message(method);
                if let Some(ms) = retry_after_ms {
                    detail = detail.with_retry_after_ms(ms);
                }
                return ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail);
            }
            Answer::Status(outcome) | Answer::Unreachable(outcome) => {
                return unreadable(&outcome, method)
            }
        }
    }
}

/// The read-back for a session reset.
///
/// Slack reports "no sessions" two ways, an empty array and the `no_active_sessions` error, and
/// both mean the same thing, so both are a confirmation. `bots_not_allowed` is neither: it says
/// this estate offers no read-back for a bot identity, which is `NotSupported` and is the answer
/// the receipt should carry rather than a gap.
fn read_user_sessions(client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
    let method = "admin.users.session.list";
    // Slack rejects either of the pair without the other, so a read with one of them is a read
    // that was never made.
    let (Some(user_id), Some(team_id)) = (
        optional(request, "slack_user_id"),
        optional(request, "team_id"),
    ) else {
        return unavailable("missing_user", method);
    };
    let call = post(method, credential::ADMIN)
        .with_body(json!({ "team_id": team_id, "user_id": user_id }));
    match ask(client, &call) {
        Answer::Applied(body) => {
            let count = body
                .get("active_sessions")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            let state = if count == 0 {
                ProbeState::ConfirmedAbsent
            } else {
                ProbeState::StillPresent
            };
            let mut observed = Map::new();
            observed.insert("slack_user_id".into(), Value::String(user_id));
            observed.insert("active_sessions".into(), Value::from(count));
            ProbeOutcome {
                state,
                observed,
                detail: Detail::code("ok").with_message(method),
            }
        }
        Answer::Refused {
            error,
            retry_after_ms,
        } => match error.as_str() {
            "no_active_sessions" => {
                let mut observed = Map::new();
                observed.insert("slack_user_id".into(), Value::String(user_id));
                observed.insert("active_sessions".into(), Value::from(0));
                ProbeOutcome {
                    state: ProbeState::ConfirmedAbsent,
                    observed,
                    detail: Detail::code(&error).with_message(method),
                }
            }
            "bots_not_allowed" => ProbeOutcome::new(ProbeState::NotSupported)
                .with_detail(Detail::code(&error).with_message(method)),
            _ => {
                let mut detail = Detail::code(&error).with_message(method);
                if let Some(ms) = retry_after_ms {
                    detail = detail.with_retry_after_ms(ms);
                }
                ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail)
            }
        },
        Answer::Status(outcome) | Answer::Unreachable(outcome) => unreadable(&outcome, method),
    }
}

/// Slack's error string, as one of the nine reasons a step result may carry.
///
/// Slack answers almost everything with HTTP 200 and `{"ok": false, "error": "..."}`, so the
/// status line carries no verdict and the error string carries all of it. Mapping lives in one
/// function, rather than beside each call, because the same string means the same thing on
/// every method and because a reader checking our reading against the Slack reference wants one
/// list to check, not nine.
///
/// An error Slack has not told us about becomes [`Reason::Internal`], with Slack's own word
/// kept in `detail.code`. Guessing a closer class for an unknown string would put a confident
/// label on something nobody has read, and the console would then have to be re-taught when we
/// learn what it meant.
pub fn reason_for(error: &str) -> Reason {
    match error {
        // Nothing was left to withdraw. A skip, never a success: see Reason::TargetAbsent.
        // `token_revoked` and `account_inactive` are the token already being dead, and
        // `app_not_found` is the app already being gone from the workspace or the org.
        "token_revoked"
        | "account_inactive"
        | "app_not_found"
        | "teams_not_found"
        | "enterprise_not_found"
        | "team_not_found"
        | "user_not_found"
        // Slack returns this when clearResolution finds no approve or restrict to clear, so
        // the restriction we meant to lift is not there.
        | "no_resolution_found" => Reason::TargetAbsent,

        // Slack is willing to serve this caller later. On an HTTP 429 the client has already
        // worked the wait out from the header; on the admin methods Slack sometimes sends this
        // string with a 200 and no header at all, and then there is no wait to report.
        "ratelimited" | "rate_limited" => Reason::RateLimited,

        // The call was understood and refused. Scope, plan level, token type, admin role and
        // network restriction all land here, because the operator's fix for every one of them
        // is the same: change what this credential is allowed to do, then run the step again.
        "missing_scope"
        | "no_permission"
        | "permission_denied"
        | "team_access_not_granted"
        | "not_allowed_token_type"
        | "enterprise_is_restricted"
        | "feature_not_enabled"
        | "access_denied"
        | "accesslimited"
        | "restricted_action"
        | "not_an_admin"
        | "admin_unauthorized"
        | "not_allowed"
        | "ekm_access_denied"
        | "app_management_app_not_installed_on_org"
        | "cannot_reset_primary_owner"
        | "two_factor_setup_required"
        | "two_factor_recovery_frozen" => Reason::NotPermitted,

        // The credential this runner was configured with is not a credential Slack accepts.
        // `token_expired` is the caller's own token having run out, which is the operator's
        // configuration to fix and not a statement about the agent.
        "invalid_auth" | "not_authed" | "not_bearer_token" | "token_expired" => Reason::NoCredential,

        // The app identity in the request does not line up. These three are specific to
        // apps.uninstall, which takes the client id and secret as well as the token, and they
        // are the only way to learn that the three were configured from different apps.
        "bad_client_secret" | "invalid_client_id" | "client_id_token_mismatch" => Reason::InvalidRequest,

        // Slack will not perform this withdrawal in this state. Unlike NotPermitted, nothing
        // about the credential is wrong: the workspace or the app is in a position where the
        // method does not apply, and a person has to resolve it in Slack.
        "can_not_uninstall"
        | "must_revoke_access"
        | "org_login_required"
        | "team_added_to_org"
        | "request_already_resolved"
        | "app_restricted_org_wide" => Reason::Conflict,

        // We built the request wrongly, or the plan named identifiers Slack cannot use
        // together. `specify_enterprise_or_teams`, `too_many_teams` and the cursor and
        // argument errors are all the shape of the call, not the state of the workspace.
        "invalid_arguments"
        | "invalid_arg_name"
        | "invalid_array_arg"
        | "invalid_form_data"
        | "invalid_charset"
        | "invalid_post_type"
        | "missing_post_type"
        | "missing_argument"
        | "missing_team"
        | "missing_user"
        | "too_many_teams"
        | "too_many_teams_provided"
        | "too_many_ids_provided"
        | "specify_enterprise_or_teams"
        | "invalid_app_id"
        | "invalid_request_id"
        | "invalid_cursor"
        // A method Slack no longer serves is this connector being out of date against the
        // current reference. Retrying cannot help and nothing in the workspace is wrong.
        | "deprecated_endpoint"
        | "method_deprecated"
        // admin.users.session.reset refuses a bot user outright. The step was aimed at an
        // identity the method does not apply to, which the operator fixes by pointing the
        // action at the member account the agent signs in as, or by dropping the step.
        | "cannot_reset_bot" => Reason::InvalidRequest,

        // Slack's own fault, and Slack says to try again.
        "internal_error" | "fatal_error" | "user_session_reset_failed" => Reason::Internal,

        // Slack answered, and the answer was that it is not serving this now. It is kept apart
        // from Internal because the operator's move is to wait, as with a transport failure,
        // rather than to look at anything.
        "service_unavailable" | "request_timeout" => Reason::EstateUnreachable,

        _ => Reason::Internal,
    }
}

/// Whether this error means the token the probe tested is dead.
///
/// The read-back may only report [`ProbeState::ConfirmedAbsent`] for these four. Every other
/// unhappy answer from `auth.test`, `ekm_access_denied` and `missing_scope` among them, is Slack
/// declining to tell us anything about the token, so the state of the access is unknown and the
/// probe says `Unavailable` instead of rounding up to confirmation.
pub fn is_dead_token(error: &str) -> bool {
    matches!(
        error,
        "invalid_auth" | "token_revoked" | "account_inactive" | "token_expired"
    )
}
