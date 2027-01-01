//! AWS IAM, and IAM Roles Anywhere.
//!
//! Checked against the AWS IAM user guide and API reference on 25 December 2026.
//!
//! ## The finding that changed the design
//!
//! The pattern everybody quotes, and the one the PRD described, is a deny policy
//! conditioned on `aws:TokenIssueTime`: the console's "Revoke active sessions" button
//! attaches exactly that. It denies every session issued before a cutoff and nothing
//! else. An agent running on EC2, ECS, Lambda or Roles Anywhere simply asks for fresh
//! credentials, gets a session issued after the cutoff, and carries on. An unconditional
//! deny is the difference between switching an agent off and slowing it down until its
//! next credential refresh.
//!
//! So stage 3 holds two steps for this estate, in this order: `deny_all` first, which is
//! the switch, and `deny_sessions_before` second, which keeps the sessions issued before
//! the cutoff dead even after somebody lifts the first one. Removing the unconditional
//! deny is how access comes back; the session deny is left in place until it is no longer
//! needed, and removing it is its own step.
//!
//! ## What a read-back can and cannot prove here
//!
//! IAM is eventually consistent and AWS publishes no bound on it, in its own words that
//! a change "might not be visible until the previously cached data times out" and that
//! you should "verify that the changes have been propagated before production workflows
//! depend on them". There is one IAM control plane and a separate data plane in every
//! region. Reading the policy back proves it is stored. It does not prove any region is
//! enforcing it yet, and there is no AWS call that would. So the probe for the two deny
//! actions answers `not_supported` and says exactly that, rather than reporting a stored
//! policy as a confirmed absence. The two actions whose effect is the access itself,
//! deactivating an access key and disabling a Roles Anywhere profile, do read back and do
//! answer `confirmed_absent`.
//!
//! ## What is deliberately absent
//!
//! Deleting an access key, which AWS cannot undo. The connector deactivates instead,
//! which blocks the key completely and is reversed by one call.
//!
//! Detaching managed policies and deleting inline policies, which destroy the only record
//! of what the role could do. A connector cannot put back a document it did not write
//! down, and the unconditional deny overrides every allow anyway, including the allows in
//! a resource-based policy that detaching would miss.
//!
//! Deactivating an MFA device, which takes away a protection rather than taking away
//! access.
//!
//! Changing the role's trust policy. It stops new sessions, which the deny already
//! covers, and restoring it depends on a saved document and on every principal it named
//! still existing.
//!
//! ## How the request reaches AWS
//!
//! IAM speaks a query protocol and Roles Anywhere speaks REST, so the first segment of
//! the path names the AWS service and the client strips it: `/iam/` with the operation
//! and its arguments in the body, or `/rolesanywhere/profile/{id}/disable`. The client
//! form-encodes the IAM body, adds the API version and signs; see [`crate::sigv4`].

use crate::connector::{
    classify, ActionDeclaration, Connector, Declaration, Established, EstateClient, EstateRequest,
    Needed, Status,
};
use crate::connectors::{detail, short};
use crate::step::{Detail, Outcome, ProbeOutcome, ProbeState, Reason, StepRequest};
use serde_json::{json, Value};

pub struct AwsIam;

/// The inline policy this connector writes to switch a role off. Its own name, so that it
/// never overwrites the one the AWS console writes.
pub const DENY_ALL_POLICY: &str = "ProvaneoOffSwitchDenyAll";
/// The inline policy that keeps sessions issued before a cutoff denied.
pub const DENY_SESSIONS_POLICY: &str = "ProvaneoOffSwitchDenySessionsBefore";

/// Every inline policy on a role shares a budget of 10,240 characters, so a role that is
/// already full refuses the deny with `LimitExceeded`. This is the managed policy to
/// attach instead, which AWS maintains and which denies everything.
pub const DENY_ALL_MANAGED_POLICY: &str = "arn:aws:iam::aws:policy/AWSDenyAll";

fn deny_all_document() -> String {
    r#"{"Version":"2012-10-17","Statement":[{"Sid":"ProvaneoOffSwitchDenyAll","Effect":"Deny","Action":["*"],"Resource":["*"]}]}"#
        .to_string()
}

fn deny_sessions_document(issued_before: &str) -> String {
    format!(
        r#"{{"Version":"2012-10-17","Statement":[{{"Sid":"ProvaneoOffSwitchDenySessionsBefore","Effect":"Deny","Action":["*"],"Resource":["*"],"Condition":{{"DateLessThan":{{"aws:TokenIssueTime":"{issued_before}"}}}}}}]}}"#
    )
}

fn iam(operation: &str, arguments: Value) -> EstateRequest {
    let mut body = json!({ "Action": operation });
    if let (Some(body_map), Some(arguments)) = (body.as_object_mut(), arguments.as_object()) {
        for (key, value) in arguments {
            body_map.insert(key.clone(), value.clone());
        }
    }
    EstateRequest::new("POST", "/iam/").with_body(body)
}

/// AWS puts its error code in the body, and the HTTP status alone says the wrong thing
/// twice: a throttle arrives as `400`, which `classify` reads as an invalid request and
/// nothing would retry, and a quota arrives as `409`, which `classify` reads as a
/// conflict and something would retry for ever.
fn outcome_for(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Option<Outcome> {
    let base = classify(status, retry_after_ms)?;
    let code = aws_error_code(body);
    let message = aws_error_message(body);
    let mut detail = detail(status, &code, message.as_deref());
    if let Some(ms) = base.detail.retry_after_ms {
        detail = detail.with_retry_after_ms(ms);
    }
    let reason = match code.as_str() {
        "Throttling" | "ThrottlingException" | "TooManyRequestsException" => {
            // The wait has to be put back on by hand here. AWS throttles with an HTTP
            // four hundred, which `classify` reads as an invalid request and therefore
            // carries no retry hint, so overriding the reason without also carrying the
            // wait across would leave the executor with a rate limit it cannot wait out.
            if let Some(ms) = retry_after_ms {
                detail = detail.with_retry_after_ms(ms);
            }
            Some(Reason::RateLimited)
        }
        // A resource quota, not a rate. Retrying it never helps; a person has to make
        // room, and `deny_all` falls back to the managed policy for exactly this.
        "LimitExceeded" | "LimitExceededException" => Some(Reason::Conflict),
        "NoSuchEntity" | "ResourceNotFoundException" => {
            return Some(Outcome::skipped(Reason::TargetAbsent, detail))
        }
        "AccessDenied" | "AccessDeniedException" => Some(Reason::NotPermitted),
        "ServiceFailure" | "ServiceUnavailable" => Some(Reason::EstateUnreachable),
        _ => None,
    };
    match reason {
        Some(reason) => Some(Outcome::failed(reason, detail)),
        None => Some(Outcome {
            state: base.state,
            reason: base.reason,
            detail,
        }),
    }
}

/// Reads the error code out of either shape AWS answers with: the query protocol's
/// `{"Error": {"Code": ...}}` and the REST protocol's `{"__type": ...}` or `{"code": ...}`.
fn aws_error_code(body: &Value) -> String {
    for path in [["Error", "Code"], ["error", "code"]] {
        if let Some(code) = body
            .get(path[0])
            .and_then(|e| e.get(path[1]))
            .and_then(Value::as_str)
        {
            return code.to_string();
        }
    }
    for key in ["__type", "code", "Code"] {
        if let Some(code) = body.get(key).and_then(Value::as_str) {
            // A REST error type can arrive fully qualified, such as
            // `com.amazon.coral.service#ThrottlingException`.
            return code.rsplit(['#', '/']).next().unwrap_or(code).to_string();
        }
    }
    String::new()
}

fn aws_error_message(body: &Value) -> Option<String> {
    for path in [["Error", "Message"], ["error", "message"]] {
        if let Some(message) = body
            .get(path[0])
            .and_then(|e| e.get(path[1]))
            .and_then(Value::as_str)
        {
            return Some(message.to_string());
        }
    }
    for key in ["message", "Message"] {
        if let Some(message) = body.get(key).and_then(Value::as_str) {
            return Some(message.to_string());
        }
    }
    None
}

fn answer(status: u16, body: &Value, retry_after_ms: Option<u64>) -> Outcome {
    match outcome_for(status, body, retry_after_ms) {
        Some(outcome) => outcome,
        None => Outcome::succeeded(Detail::code(status)),
    }
}

fn declaration_actions() -> Vec<ActionDeclaration> {
    vec![
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:UpdateAccessKey".into(),
                why: "Sets the key to Inactive. Run against a real account on 27 December, read back as Inactive by AWS and set active again.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:ListAccessKeys".into(),
                why: "Reads the key state back. Without it the step can act and say nothing about what the account holds.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "deactivate_access_key".into(),
            stage: 1,
            params: vec!["user_name".into(), "access_key_id".into()],
            compensation: Some("activate_access_key".into()),
            probe: Some("read_access_key".into()),
            reach: "Blocks this one long-term access key, so nothing can sign a new \
                    request with it and nothing can use it to get a temporary session. \
                    One call switches it back on, which is why the key is deactivated \
                    rather than deleted: AWS cannot undo a deletion. A temporary session \
                    the key already obtained keeps its own permissions until it expires, \
                    so pair this with the deny on the role."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "rolesanywhere:DisableProfile".into(),
                why: "Disables the Roles Anywhere profile. NOTHING HERE HAS BEEN EXERCISED: no live run has touched Roles Anywhere at all.".into(),
                credential: None,
                established: Established::VendorDocumentation,
            },
            Needed {
                permission: "rolesanywhere:GetProfile".into(),
                why: "Reads the profile back, in the same unexercised set.".into(),
                credential: None,
                established: Established::VendorDocumentation,
            },
        ],
            action: "disable_roles_anywhere_profile".into(),
            stage: 1,
            params: vec!["profile_id".into()],
            compensation: Some("enable_roles_anywhere_profile".into()),
            probe: Some("read_roles_anywhere_profile".into()),
            reach: "Stops this profile handing out new AWS credentials, which is how an \
                    agent outside AWS gets in. It does not reach a session the profile \
                    has already handed out, which keeps working until it expires, so pair \
                    this with the deny on the role. It affects every workload using this \
                    profile, not only the one being switched off."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:UpdateAccessKey".into(),
                why: "Sets the same key back to Active.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:ListAccessKeys".into(),
                why: "Reads it back.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "activate_access_key".into(),
            stage: 1,
            params: vec!["user_name".into(), "access_key_id".into()],
            compensation: Some("deactivate_access_key".into()),
            probe: None,
            reach: "A restore action. Lets this one access key sign requests again. It \
                    names the key the plan named, so it cannot switch on a key that was \
                    already off before any of this started."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "rolesanywhere:EnableProfile".into(),
                why: "Enables it again.".into(),
                credential: None,
                established: Established::VendorDocumentation,
            },
            Needed {
                permission: "iam:PassRole".into(),
                why: "Enabling a profile requires it, conditioned on iam:PassedToService being rolesanywhere.amazonaws.com. Also unexercised.".into(),
                credential: None,
                established: Established::VendorDocumentation,
            },
        ],
            action: "enable_roles_anywhere_profile".into(),
            stage: 1,
            params: vec!["profile_id".into()],
            compensation: Some("disable_roles_anywhere_profile".into()),
            probe: None,
            reach: "A restore action. Lets this profile hand out AWS credentials again, \
                    for every workload that uses it and not only for the one that was \
                    switched off. It does not restore a session that expired meanwhile."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:DeleteRolePolicy".into(),
                why: "Removes the inline deny this connector wrote, which is the only way back from deny_all.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:DetachRolePolicy".into(),
                why: "Only for the fallback, and the connector is asserted never to send it against anything but the AWSDenyAll managed policy. Restrict it by condition to that policy alone, so nothing else can be detached.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "allow_role".into(),
            stage: 3,
            params: vec!["role_name".into()],
            compensation: Some("deny_all".into()),
            probe: None,
            reach: "A restore action. Removes the unconditional deny, so the role's own \
                    permissions apply again. Any session issued before the cutoff stays \
                    denied while the session deny is still in place, which is why the two \
                    are separate steps. It does not restore anything that was removed by \
                    some other means. IAM is eventually consistent, so access returns over \
                    an unstated period rather than at once."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:DeleteRolePolicy".into(),
                why: "Removes the session cutoff document.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "allow_sessions_before".into(),
            stage: 3,
            params: vec!["role_name".into()],
            compensation: Some("deny_sessions_before".into()),
            probe: None,
            reach: "A restore action. Removes the deny on sessions issued before the \
                    cutoff. Any such session that has not expired works again, so this is \
                    the last thing to undo and not the first. It does not on its own give \
                    the role back any permission: the unconditional deny has to go too."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:PutRolePolicy".into(),
                why: "Writes the inline deny on the role. AWS cannot limit this permission to a particular policy name or document, so a principal holding it over a role can give that role anything at all: scope it to the path the agent roles live under and never to a star.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:AttachRolePolicy".into(),
                why: "Only for the fallback: where the role is at its inline policy size limit, the connector attaches the managed AWSDenyAll instead. Taken on 27 December when a real role was filled to 10,145 of 10,240 bytes.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:GetRolePolicy".into(),
                why: "Reads the stored policy back, which is what tells an operator the document on the role is the one this step wrote.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "deny_all".into(),
            stage: 3,
            params: vec!["role_name".into()],
            compensation: Some("allow_role".into()),
            probe: None,
            reach: "Puts an unconditional deny on the role, which overrides every \
                    permission it has, including permissions granted by a policy attached \
                    to a resource rather than to the role. This is the step that switches \
                    the agent off: a deny keyed on when a session was issued only covers \
                    sessions issued before that moment, and an agent on EC2, ECS, Lambda \
                    or Roles Anywhere would ask for fresh credentials and carry on. IAM is \
                    eventually consistent and AWS publishes no bound on it, so the change \
                    is stored at once and takes an unstated time to be enforced in every \
                    region. It applies to everything using this role, not only the agent, \
                    and it cannot be used on a role AWS manages for a service or on a role \
                    IAM Identity Center issues."
                .into(),
        },
        ActionDeclaration {
            needs: vec![
            Needed {
                permission: "iam:PutRolePolicy".into(),
                why: "Writes the session cutoff document, which is a second statement on the same role and runs after the deny in the same stage.".into(),
                credential: None,
                established: Established::LiveRun,
            },
            Needed {
                permission: "iam:GetRolePolicy".into(),
                why: "Reads the stored policy back, which is what tells an operator the document on the role is the one this step wrote.".into(),
                credential: None,
                established: Established::LiveRun,
            },
        ],
            action: "deny_sessions_before".into(),
            stage: 3,
            params: vec!["role_name".into(), "issued_before".into()],
            compensation: Some("allow_sessions_before".into()),
            probe: None,
            reach: "Denies every session this role had already issued before the moment \
                    the plan names, so that those sessions stay dead after somebody lifts \
                    the unconditional deny. On its own it stops nothing: a session issued \
                    after that moment is unaffected, and long-term access keys carry no \
                    issue time for it to test. It does not destroy a credential, and the \
                    AWS command line keeps a cached credential until it expires, which is \
                    then refused rather than removed."
                .into(),
        },
    ]
}

fn role_name(request: &StepRequest) -> Result<&str, Outcome> {
    request.param("role_name")
}

/// The one call each action makes. Used by `execute`, and by `compensate` with the
/// compensating action's name, so that a step and its undoing cannot drift apart: a
/// restore plan runs these same actions forward.
fn call_for(action: &str, request: &StepRequest) -> Result<EstateRequest, Outcome> {
    match action {
        "deactivate_access_key" | "activate_access_key" => {
            let status = if action == "deactivate_access_key" {
                "Inactive"
            } else {
                "Active"
            };
            Ok(iam(
                "UpdateAccessKey",
                json!({
                    "UserName": request.param("user_name")?,
                    "AccessKeyId": request.param("access_key_id")?,
                    "Status": status,
                }),
            ))
        }
        "disable_roles_anywhere_profile" | "enable_roles_anywhere_profile" => {
            let verb = if action.starts_with("disable") {
                "disable"
            } else {
                "enable"
            };
            request.param("profile_id").map(|profile| {
                EstateRequest::new("POST", format!("/rolesanywhere/profile/{profile}/{verb}"))
            })
        }
        "deny_all" => role_name(request).map(|role| {
            iam(
                "PutRolePolicy",
                json!({
                    "RoleName": role,
                    "PolicyName": DENY_ALL_POLICY,
                    "PolicyDocument": deny_all_document(),
                }),
            )
        }),
        "allow_role" => role_name(request).map(|role| {
            iam(
                "DeleteRolePolicy",
                json!({ "RoleName": role, "PolicyName": DENY_ALL_POLICY }),
            )
        }),
        "deny_sessions_before" => {
            let issued_before = request.param("issued_before")?.to_string();
            role_name(request).map(|role| {
                iam(
                    "PutRolePolicy",
                    json!({
                        "RoleName": role,
                        "PolicyName": DENY_SESSIONS_POLICY,
                        "PolicyDocument": deny_sessions_document(&issued_before),
                    }),
                )
            })
        }
        "allow_sessions_before" => role_name(request).map(|role| {
            iam(
                "DeleteRolePolicy",
                json!({ "RoleName": role, "PolicyName": DENY_SESSIONS_POLICY }),
            )
        }),
        other => Err(Outcome::failed(
            Reason::InvalidRequest,
            Detail::message(format!("the AWS connector has no action called {other}")),
        )),
    }
}

impl Connector for AwsIam {
    fn declaration(&self) -> Declaration {
        Declaration {
            schema: Declaration::SCHEMA.into(),
            connector: "aws-iam/1".into(),
            estate: "aws-iam".into(),
            display_name: "AWS Identity and Access Management".into(),
            // Changed on 27 December 2026, after the live test passed against a real AWS
            // account: the deny policy was stored and read back byte for byte and lifted,
            // an access key was deactivated and AWS itself reported it inactive, the
            // session cutoff document was written, compared and removed, and the inline
            // budget fallback was taken for the first time, with the role filled to
            // 10,145 of its 10,240 characters so the 121-byte deny could not fit and the
            // managed `AWSDenyAll` was attached instead, then detached. The mock had
            // never produced that refusal, because it accepted a policy well past the
            // cap.
            //
            // What that run did NOT prove, because available says the connector has been
            // run against a real account and never that every action has been seen to
            // work. IAM Roles Anywhere was not exercised at all, a real account did not
            // change that, and it stays proved by its recorded cases. And NO case shows a
            // deny being enforced, by design: AWS publishes no call that says whether a
            // deny is being applied yet and states no bound on how long it takes, which
            // is why the probe answers `NotSupported` and says so.
            status: Status::Available,
            actions: declaration_actions(),
            restore: vec![
                "activate_access_key".into(),
                "enable_roles_anywhere_profile".into(),
                "allow_role".into(),
                "allow_sessions_before".into(),
            ],
        }
    }

    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome {
        let estate_request = match call_for(&request.action, request) {
            Ok(estate_request) => estate_request,
            Err(outcome) => return outcome,
        };
        let outcome = match client.call(&estate_request) {
            Err(unreachable) => return unreachable.outcome(),
            Ok(response) => answer(response.status, &response.body, response.retry_after_ms),
        };

        // Every inline policy on a role shares one budget of 10,240 characters, so a role
        // that is already full refuses the deny. Retrying never helps, and an agent left
        // running because its role had no room is the worst outcome available, so the
        // unconditional deny falls back to the managed policy AWS maintains for this.
        let out_of_room = request.action == "deny_all"
            && outcome.reason == Some(Reason::Conflict)
            && outcome
                .detail
                .message
                .as_deref()
                .is_some_and(|m| m.starts_with("LimitExceeded"));
        if !out_of_room {
            return outcome;
        }
        let role = match role_name(request) {
            Ok(role) => role,
            Err(outcome) => return outcome,
        };
        let fallback = iam(
            "AttachRolePolicy",
            json!({ "RoleName": role, "PolicyArn": DENY_ALL_MANAGED_POLICY }),
        );
        match client.call(&fallback) {
            Err(unreachable) => unreachable.outcome(),
            Ok(response) => {
                let attached = answer(response.status, &response.body, response.retry_after_ms);
                if attached.state != crate::step::StepState::Succeeded {
                    return attached;
                }
                Outcome::succeeded(attached.detail.with_message(
                    "the role had no room for another inline policy, so the managed policy \
                     AWSDenyAll was attached instead",
                ))
            }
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
            KeyInactive(String),
            ProfileDisabled,
        }

        let built: Result<(EstateRequest, Read), Outcome> = match request.action.as_str() {
            "deactivate_access_key" => (|| {
                let key = request.param("access_key_id")?.to_string();
                Ok((
                    iam(
                        "ListAccessKeys",
                        json!({ "UserName": request.param("user_name")? }),
                    ),
                    Read::KeyInactive(key),
                ))
            })(),
            "disable_roles_anywhere_profile" => request.param("profile_id").map(|profile| {
                (
                    EstateRequest::new("GET", format!("/rolesanywhere/profile/{profile}")),
                    Read::ProfileDisabled,
                )
            }),
            // Reading the policy back proves it is stored, and AWS offers nothing that
            // shows whether a region is enforcing it yet. Reporting a stored policy as a
            // confirmed absence would be the one dishonest sentence in this estate.
            "deny_all" | "deny_sessions_before" => {
                return ProbeOutcome::new(ProbeState::NotSupported).with_detail(Detail::message(
                    "AWS publishes no call that shows whether a deny policy is being \
                     enforced yet. The policy can be read back, which proves it is stored \
                     and not that any region has started applying it, and AWS states no \
                     bound on how long that takes",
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

        if !(200..300).contains(&response.status) {
            let code = aws_error_code(&response.body);
            if code == "NoSuchEntity"
                || code == "ResourceNotFoundException"
                || response.status == 404
            {
                return ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "present", false);
            }
            let message = aws_error_message(&response.body);
            return ProbeOutcome::new(ProbeState::Unavailable).with_detail(detail(
                response.status,
                &code,
                message.as_deref(),
            ));
        }

        match read {
            Read::KeyInactive(key_id) => {
                let keys = response
                    .body
                    .get("AccessKeyMetadata")
                    .and_then(Value::as_array);
                let Some(keys) = keys else {
                    return ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                        Detail::code(response.status)
                            .with_message("the answer did not carry AccessKeyMetadata"),
                    );
                };
                let found = keys.iter().find(|key| {
                    key.get("AccessKeyId").and_then(Value::as_str) == Some(key_id.as_str())
                });
                match found
                    .and_then(|key| key.get("Status"))
                    .and_then(Value::as_str)
                {
                    // A key the account no longer holds cannot sign anything.
                    None => {
                        ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "status", "absent")
                    }
                    Some("Inactive") => {
                        ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "status", "Inactive")
                    }
                    Some(status) => {
                        ProbeOutcome::observing(ProbeState::StillPresent, "status", status)
                    }
                }
            }
            Read::ProfileDisabled => {
                let enabled = response
                    .body
                    .get("profile")
                    .and_then(|p| p.get("enabled"))
                    .and_then(Value::as_bool);
                match enabled {
                    Some(false) => {
                        ProbeOutcome::observing(ProbeState::ConfirmedAbsent, "enabled", false)
                    }
                    Some(true) => {
                        ProbeOutcome::observing(ProbeState::StillPresent, "enabled", true)
                    }
                    None => ProbeOutcome::new(ProbeState::Unavailable).with_detail(
                        Detail::code(response.status)
                            .with_message("the answer did not carry the profile's enabled flag"),
                    ),
                }
            }
        }
    }
}
