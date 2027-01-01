//! Withdrawing one agent's GitHub App access.
//!
//! An agent that acts on GitHub does it through a GitHub App installation. It holds an
//! installation access token, the token lives an hour, and something mints it a new one when
//! it expires. The lever that matters is therefore the installation and not the token:
//! suspending the installation stops the next token being issued, and it is a lever the app
//! can pull with nothing but its own private key.
//!
//! That shapes everything here.
//!
//! The one real withdrawal is `suspend_installation`. It is reversible, which is why its
//! compensation is a real action and not a null, and it is the only action in this connector
//! whose effect GitHub will show back to a reader.
//!
//! `revoke_installation_tokens` is narrower than its name suggests, and the reach sentence
//! says so. GitHub's endpoint revokes the token the caller is authenticating with, so it
//! reaches a token this runner minted and still holds, and nothing the agent holds. It is
//! planned only where the runner is the token broker for the agent, which the client knows
//! from its own settings and this half of the connector cannot see.
//!
//! What this connector does not claim, anywhere: that an installation token already issued
//! stops working the moment the installation is suspended. GitHub does not document that
//! either way. `GITHUB-REACH.md` says so in the words a security buyer needs, and no result
//! and no reach sentence in this file says otherwise.
//!
//! Two credentials, named per call. A call about an installation is signed with the app's own
//! key, and `DELETE /installation/token` is authenticated with the very token it revokes. The
//! two are not interchangeable, so each request names which it needs and a recorded exchange
//! proves which was asked for.

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, Established, EstateClient, EstateRequest,
    EstateResponse, Needed, Status,
};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::Value;

/// The credential a call about an installation is signed with: a JWT the client mints from
/// the app's own private key. Named rather than assumed, because the other credential on this
/// estate would be accepted by nothing on these three paths.
const CREDENTIAL_APP: &str = "app";

/// The credential `DELETE /installation/token` is authenticated with, which is the token the
/// call revokes. There is no other way to name the token to GitHub.
const CREDENTIAL_INSTALLATION_TOKEN: &str = "installation_token";

/// The one identifier a step carries. Numeric, and checked before it is put in a path.
const PARAM_INSTALLATION_ID: &str = "installation_id";

pub const ACTION_SUSPEND: &str = "suspend_installation";
pub const ACTION_UNSUSPEND: &str = "unsuspend_installation";
pub const ACTION_READ: &str = "read_installation";
pub const ACTION_REVOKE_TOKENS: &str = "revoke_installation_tokens";

#[derive(Debug, Clone, Copy, Default)]
pub struct Github;

impl Github {
    pub fn new() -> Self {
        Self
    }
}

impl Connector for Github {
    fn declaration(&self) -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.into(),
            connector: "github/1".into(),
            estate: "github".into(),
            display_name: "GitHub".into(),
            // Live tested on 25 December 2026 against a test app installed on a throwaway
            // repository in the provaneo organisation. GitHub reported `suspended_at` and
            // `suspended_by` read back from its own records after the suspend, and cleared
            // both after the unsuspend, so the effect was confirmed in GitHub rather than
            // in this client's idea of it. A second suspend on an already suspended
            // installation answered 204 as well, which is what `idempotency_key` promises.
            // What this says is narrow and deliberate: the calls work against the real API.
            // It says nothing about an installation access token issued before the suspend,
            // which GitHub documents nothing about and which this connector's reach
            // sentences decline to claim.
            status: Status::Available,
            actions: vec![
                ActionDeclaration {
                    needs: vec![
                Needed {
                    permission: "the app's own private key".into(),
                    established: Established::LiveRun,
                    why: "Suspending an installation is done by the app itself, signed with a JWT this client mints from that key. GitHub grants it no permission for this: being the app is the authority.".into(),
                    credential: Some(CREDENTIAL_APP.into()),
                },
            ],
                    action: ACTION_SUSPEND.into(),
                    // Stage 4, withdraw_application_access: the PRD puts GitHub there because
                    // an app installation is narrower in blast radius than an identity
                    // provider session, so a half-finished stage here does least harm.
                    stage: 4,
                    params: vec![PARAM_INSTALLATION_ID.into()],
                    compensation: Some(ACTION_UNSUSPEND.into()),
                    probe: Some(ACTION_READ.into()),
                    reach: "Suspends this app installation, so GitHub issues no further \
                            installation access tokens for it and the app's own API calls \
                            and webhook deliveries for that account stop. It does not reach \
                            an installation access token that GitHub already issued: GitHub \
                            does not document what happens to one, so it may keep working \
                            until it expires, within the hour. It does not reach a personal \
                            access token, an SSH key, a deploy key or an OAuth app \
                            authorisation held by the same person, and it does not reach a \
                            copy of data already taken out of GitHub."
                        .into(),
                },
                ActionDeclaration {
                    needs: vec![
                Needed {
                    permission: "the app's own private key".into(),
                    established: Established::LiveRun,
                    why: "Lifting the suspension is the same call with the method reversed, signed the same way.".into(),
                    credential: Some(CREDENTIAL_APP.into()),
                },
            ],
                    action: ACTION_UNSUSPEND.into(),
                    stage: 4,
                    params: vec![PARAM_INSTALLATION_ID.into()],
                    // Suspending again is what puts an unsuspend back, which is what makes
                    // this pair reversible in both directions, so the compiler may plan
                    // either of them without a written acceptance from the tenant.
                    compensation: Some(ACTION_SUSPEND.into()),
                    probe: Some(ACTION_READ.into()),
                    reach: "Lifts the suspension on this app installation, so GitHub issues \
                            installation access tokens for it again. It does not restore a \
                            token that expired while the installation was suspended, and it \
                            cannot recover access the installation lost for any other \
                            reason, such as a permission an administrator changed in the \
                            meantime."
                        .into(),
                },
                ActionDeclaration {
                    needs: vec![
                Needed {
                    permission: "the app's own private key".into(),
                    established: Established::LiveRun,
                    why: "Reads the installation back to see whether it is suspended. No repository, account or organisation permission is involved.".into(),
                    credential: Some(CREDENTIAL_APP.into()),
                },
            ],
                    action: ACTION_READ.into(),
                    // Stage 5, verify. The compiler generates the stage 5 step for this
                    // estate from the probe named above; it is declared as an action because
                    // the executor needs a name to put in that step.
                    stage: 5,
                    params: vec![PARAM_INSTALLATION_ID.into()],
                    // A read changes nothing, so there is nothing to put back. This is the
                    // one null compensation in the connector that is not a warning.
                    compensation: None,
                    probe: None,
                    reach: "Reads the installation back and reports it absent only when \
                            GitHub returns a suspension timestamp on it. It does not tell \
                            you whether a token issued before the suspension is still being \
                            accepted, and it cannot see anything outside this installation."
                        .into(),
                },
                ActionDeclaration {
                    needs: vec![
                Needed {
                    permission: "an installation access token".into(),
                    established: Established::LiveRun,
                    why: "DELETE /installation/token is authenticated with the very token it revokes, so what this needs is the token itself rather than a permission.".into(),
                    credential: Some(CREDENTIAL_INSTALLATION_TOKEN.into()),
                },
            ],
                    action: ACTION_REVOKE_TOKENS.into(),
                    stage: 4,
                    params: vec![PARAM_INSTALLATION_ID.into()],
                    // GitHub offers nothing that puts a revoked token back. A new token is a
                    // new token, minted by the broker, and that is the restore path.
                    compensation: None,
                    probe: None,
                    reach: "Revokes the installation access tokens this runner minted for \
                            this installation and still holds. It reaches only those tokens. \
                            It does not reach a token the agent holds, a token any other \
                            system minted, or a token this runner has already discarded, \
                            because GitHub's endpoint revokes the token the caller is \
                            authenticating with and nothing else. Plan it only where this \
                            runner is the token broker for the agent."
                        .into(),
                },
            ],
            restore: vec![ACTION_UNSUSPEND.into()],
        }
    }

    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        match request.action.as_str() {
            ACTION_SUSPEND => self.set_suspended(client, request, true),
            ACTION_UNSUSPEND => self.set_suspended(client, request, false),
            ACTION_REVOKE_TOKENS => self.revoke_installation_tokens(client, request),
            ACTION_READ => self.read_as_step(client, request),
            // A plan that names an action this version dropped is a real thing that happens
            // during an upgrade, and it must not look like either a success or an outage.
            other => Outcome::failed(
                Reason::InvalidRequest,
                Detail::code("unknown_action")
                    .with_message(format!("github/1 declares no action {other}")),
            ),
        }
    }

    /// The pair is reversible in both directions, so each is the other's undo. The read and
    /// the token revocation have none: a read changed nothing, and GitHub offers nothing that
    /// puts a revoked token back.
    fn compensate(&self, client: &dyn EstateClient, request: &StepRequest) -> Option<Outcome> {
        match request.action.as_str() {
            ACTION_SUSPEND => Some(self.set_suspended(client, request, false)),
            ACTION_UNSUSPEND => Some(self.set_suspended(client, request, true)),
            _ => None,
        }
    }

    /// Reads the installation back on behalf of whichever action was asked for.
    ///
    /// The request carries the primary action, not the name of the probe, so the declaration
    /// decides: an action that names a probe is read back, and an action that names none
    /// answers `NotSupported` without a call. Reading the declaration rather than matching on
    /// a list keeps the two from drifting apart.
    fn probe(&self, client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome {
        let declares_probe = self
            .declaration()
            .action(&request.action)
            .is_some_and(|a| a.probe.is_some());
        if !declares_probe {
            return ProbeOutcome::new(ProbeState::NotSupported).with_detail(
                Detail::code("not_supported").with_message(format!(
                    "github/1 reads back only {ACTION_READ}, which {} does not name",
                    request.action
                )),
            );
        }
        match self.installation_id(request) {
            Ok(id) => self.read_installation(client, &id).probe,
            Err(_) => ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                Detail::code("invalid_param")
                    .with_message("installation_id is missing or is not a number"),
            ),
        }
    }
}

/// A read-back, in both the forms its two callers need.
///
/// The probe is what stage 5 reports and the outcome is what a read run as a step reports.
/// They are built together, from one answer, so that a read that could not be made cannot
/// come out as a failed step beside a probe that confirms something.
struct ReadBack {
    probe: ProbeOutcome,
    step: Outcome,
}

impl Github {
    /// PUT or DELETE on the suspension sub-resource, which is the same path with a different
    /// method. Written as one function because the two must not drift: a bug that suspended
    /// on the restore path would be the worst kind this connector could have.
    fn set_suspended(
        &self,
        client: &dyn EstateClient,
        request: &StepRequest,
        suspend: bool,
    ) -> Outcome {
        let installation_id = match self.installation_id(request) {
            Ok(id) => id,
            Err(outcome) => return outcome,
        };
        let method = if suspend { "PUT" } else { "DELETE" };
        let call = EstateRequest::new(
            method,
            format!("/app/installations/{installation_id}/suspended"),
        )
        .with_credential(CREDENTIAL_APP);

        let response = match client.call(&call) {
            Ok(response) => response,
            Err(unreachable) => return unreachable.outcome(),
        };
        // Nothing was there to suspend, so nothing was suspended: `classify` already answers a
        // 404 here as a skip with `target_absent`, which is the honest reading, because
        // calling it a revocation would claim an effect on an installation that does not
        // exist.
        match read(&response) {
            Some(outcome) => outcome,
            None => Outcome::succeeded(Detail::code(response.status)),
        }
    }

    /// DELETE /installation/token, authenticated with the token being revoked.
    ///
    /// Whether this runner is the token broker, and whether it holds a token at this moment,
    /// are settings and secrets the client reads. This half names the credential it needs and
    /// nothing more: a connector that tried to decide for itself would be deciding from
    /// nothing.
    fn revoke_installation_tokens(
        &self,
        client: &dyn EstateClient,
        request: &StepRequest,
    ) -> Outcome {
        // Checked even though it is not in the path, because a plan that cannot name the
        // installation is a plan whose receipt could not say which agent was switched off.
        if let Err(outcome) = self.installation_id(request) {
            return outcome;
        }
        let call = EstateRequest::new("DELETE", "/installation/token")
            .with_credential(CREDENTIAL_INSTALLATION_TOKEN);

        let response = match client.call(&call) {
            Ok(response) => response,
            Err(unreachable) => return unreachable.outcome(),
        };
        // GitHub answers 404 when the token it was handed is not one it would revoke. There
        // was nothing to revoke, which is a skip for the same reason a 404 on suspend is, and
        // `classify` reaches it the same way.
        match read(&response) {
            Some(outcome) => outcome,
            None => Outcome::succeeded(Detail::code(response.status)),
        }
    }

    /// The verify stage's step, which reads the installation.
    ///
    /// The step state says whether the read-back happened, and the probe says what it saw.
    /// They are deliberately two answers: a read that succeeded and found the installation
    /// still live is a step that did its job and a probe that confirms nothing.
    fn read_as_step(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        match self.installation_id(request) {
            Ok(id) => self.read_installation(client, &id).step,
            Err(outcome) => outcome,
        }
    }

    /// GET /app/installations/{id}, read into a probe and a step answer at once.
    ///
    /// `ConfirmedAbsent` is returned only when GitHub sends a `suspended_at` that is a
    /// non-null string. Not when the field is missing, which would mean a response shape this
    /// connector does not recognise, and not on a 404, which says the installation is not one
    /// this app can see and leaves the reason why unanswered. Rounding either of those up to
    /// a confirmation is the single mistake this whole component exists to avoid.
    fn read_installation(&self, client: &dyn EstateClient, installation_id: &str) -> ReadBack {
        let call = EstateRequest::new("GET", format!("/app/installations/{installation_id}"))
            .with_credential(CREDENTIAL_APP);

        let response = match client.call(&call) {
            Ok(response) => response,
            Err(unreachable) => {
                let step = unreachable.outcome();
                return ReadBack {
                    probe: ProbeOutcome::observing(
                        ProbeState::Unavailable,
                        PARAM_INSTALLATION_ID,
                        installation_id,
                    )
                    .with_detail(step.detail.clone()),
                    step,
                };
            }
        };

        if let Some(step) = read(&response) {
            // A read that did not happen. Every one of these is `Unavailable`, the 404
            // included: a GitHub that says it has no such installation cannot be told apart
            // from an app that has lost sight of one, and neither is the estate reporting a
            // suspension. The step keeps whatever `classify` said, so an operator still sees
            // a refusal as a refusal rather than as an outage.
            return ReadBack {
                probe: ProbeOutcome::observing(
                    ProbeState::Unavailable,
                    PARAM_INSTALLATION_ID,
                    installation_id,
                )
                .with_detail(step.detail.clone()),
                step,
            };
        }

        let detail = Detail::code(response.status);
        let suspended_at = response
            .body
            .get("suspended_at")
            .cloned()
            .unwrap_or(Value::Null);
        let suspended_by = response
            .body
            .get("suspended_by")
            .and_then(|v| v.get("login"))
            .cloned()
            .unwrap_or(Value::Null);
        let state = match suspended_at.as_str() {
            Some(at) if !at.trim().is_empty() => ProbeState::ConfirmedAbsent,
            // Read back and still issuing tokens. The plan says so, and nobody reads this as
            // a confirmation of anything.
            _ => ProbeState::StillPresent,
        };

        let mut probe = ProbeOutcome::observing(state, PARAM_INSTALLATION_ID, installation_id);
        probe.observed.insert("suspended_at".into(), suspended_at);
        probe.observed.insert("suspended_by".into(), suspended_by);
        ReadBack {
            probe: probe.with_detail(detail.clone()),
            step: Outcome::succeeded(detail),
        }
    }

    /// Reads and checks the one identifier a step carries, before it reaches a request path.
    ///
    /// GitHub installation ids are decimal, so anything else is a plan this connector will
    /// not act on. Checking rather than escaping is the stricter choice and it keeps a value
    /// from a plan out of the shape of a request entirely.
    fn installation_id(&self, request: &StepRequest) -> Result<String, Outcome> {
        let raw = request.param(PARAM_INSTALLATION_ID)?;
        if !is_numeric_id(raw) {
            return Err(Outcome::failed(
                Reason::InvalidRequest,
                Detail::code("invalid_param").with_message("installation_id is not a number"),
            ));
        }
        Ok(raw.to_string())
    }
}

/// One GitHub answer, read into the fixed vocabulary. `None` means the estate accepted it.
///
/// Rate limiting is tested before `classify` is asked, and that order is the whole point of
/// this function. GitHub answers a primary or secondary rate limit with either 403 or 429,
/// and `classify` is deliberately blunt about a 403: it is `not_permitted`. A rate limit
/// reported as a permission fault is an operational lie, and it sends an operator to look at
/// app permissions that are not wrong, so this estate decides that one case for itself and
/// routes everything else through `classify` as the contract requires.
fn read(response: &EstateResponse) -> Option<Outcome> {
    if is_rate_limited(response) {
        let mut detail = Detail::code(response.status);
        if let Some(message) = short_message(response) {
            detail = detail.with_message(message);
        }
        if let Some(ms) = response.retry_after_ms {
            detail = detail.with_retry_after_ms(ms);
        }
        return Some(Outcome::failed(Reason::RateLimited, detail));
    }
    let mut outcome = classify(response.status, response.retry_after_ms)?;
    if let Some(message) = short_message(response) {
        outcome.detail = outcome.detail.with_message(message);
    }
    Some(outcome)
}

/// GitHub signals a rate limit two ways that reach this half, and either is enough.
///
/// 429 is unambiguous. A 403 is not, so the body is read for the word GitHub puts there, and
/// a wait the client worked out is taken as the same signal. That holds because of what the
/// client does and not because of what GitHub sends: GitHub puts `x-ratelimit-reset` on
/// nearly every answer, a plain permission refusal included, and the client sets a wait from
/// that reset only where `x-ratelimit-remaining` is zero. Without that rule every permission
/// refusal would read as a rate limit here. Only non-success statuses reach this, so a
/// successful call that happened to exhaust the window is still a success.
fn is_rate_limited(response: &EstateResponse) -> bool {
    if response.status == 429 {
        return true;
    }
    if response.status != 403 {
        return false;
    }
    if response.retry_after_ms.is_some() {
        return true;
    }
    let body = response.body.to_string().to_lowercase();
    body.contains("rate limit") || body.contains("rate-limit") || body.contains("abuse detection")
}

/// GitHub's own sentence, when it sent one.
///
/// Only the `message` member is taken. The rest of an error body carries a documentation link
/// and sometimes an echo of the request, and an echo is the one place something that should
/// not travel could ride out of a connector into a receipt.
fn short_message(response: &EstateResponse) -> Option<String> {
    response
        .body
        .get("message")?
        .as_str()
        .map(str::to_string)
        .filter(|m| !m.trim().is_empty())
}

fn is_numeric_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit())
}
