//! The AWS cases, replayed, and the things a recording cannot prove.
//!
//! The recorded cases assert the call as well as the verdict, which matters more on this
//! estate than on any other. Four of the eight actions are a `PutRolePolicy` or a
//! `DeleteRolePolicy` differing only in a policy name and a document, so a connector that
//! reached the right verdict through the wrong body would have written the wrong policy, or
//! deleted one somebody else wrote. The tests here cover what a recording cannot say: that
//! the documents are exactly these bytes, that the fallback fires for one action and one
//! error and nothing else, that no call this connector can make destroys anything, and that
//! the check for a deny can never answer that the access is gone.

use recorder_switch::connector::{
    Connector, Declaration, EstateClient, EstateRequest, EstateResponse, Status, Unreachable,
};
use recorder_switch::connectors::aws::{
    AwsIam, DENY_ALL_MANAGED_POLICY, DENY_ALL_POLICY, DENY_SESSIONS_POLICY,
};
use recorder_switch::fixtures;
use recorder_switch::step::{ProbeState, Reason, StepRequest, StepState};
use serde_json::{json, Map, Value};
use std::sync::Mutex;

const ROLE: &str = "acme-refund-bot";
const USER: &str = "acme-refund-bot-key-holder";
const KEY: &str = "AKIAIOSFODNN7EXAMPLE";
const PROFILE: &str = "1f2e3d4c-5b6a-7980-a1b2-c3d4e5f60718";
const CUTOFF: &str = "2026-12-25T06:11:04Z";

fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("aws-iam-1")
}

fn all_fixtures() -> Vec<fixtures::Fixture> {
    fixtures::load_directory(&fixtures_dir()).expect("the fixtures load")
}

fn step(action: &str, params: Value) -> StepRequest {
    let params: Map<String, Value> = match params {
        Value::Object(map) => map,
        other => panic!("params must be an object, not {other}"),
    };
    StepRequest {
        plan_id: "rvp_01JQ8F3K2M4P6R8T0V2X4Z6B8D".into(),
        step_id: "rvs_01JQ8F3K2M0001".into(),
        stage: 3,
        estate: "aws-iam".into(),
        estate_instance: Some("111122223333".into()),
        connector: "aws-iam/1".into(),
        action: action.into(),
        params,
        idempotency_key: format!("sha256:{}", "0".repeat(64)),
    }
}

/// Every action with the parameters it declares, so that a test can walk all of them
/// without naming each one twice.
fn every_action() -> Vec<(&'static str, Value)> {
    vec![
        (
            "deactivate_access_key",
            json!({"user_name": USER, "access_key_id": KEY}),
        ),
        (
            "activate_access_key",
            json!({"user_name": USER, "access_key_id": KEY}),
        ),
        (
            "disable_roles_anywhere_profile",
            json!({"profile_id": PROFILE}),
        ),
        (
            "enable_roles_anywhere_profile",
            json!({"profile_id": PROFILE}),
        ),
        ("deny_all", json!({"role_name": ROLE})),
        ("allow_role", json!({"role_name": ROLE})),
        (
            "deny_sessions_before",
            json!({"role_name": ROLE, "issued_before": CUTOFF}),
        ),
        ("allow_sessions_before", json!({"role_name": ROLE})),
    ]
}

/// Records every call and answers each one the same way. Used where the question is what
/// the connector sent rather than what it made of the answer.
struct Recorder {
    calls: Mutex<Vec<EstateRequest>>,
    status: u16,
    body: Value,
}

impl Recorder {
    fn ok() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            status: 200,
            body: json!({}),
        }
    }
    fn answering(status: u16, body: Value) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            status,
            body,
        }
    }
    fn calls(&self) -> Vec<EstateRequest> {
        self.calls
            .lock()
            .expect("the recorder is not poisoned")
            .clone()
    }
    fn only_call(&self) -> EstateRequest {
        let calls = self.calls();
        assert_eq!(calls.len(), 1, "expected exactly one call, got {calls:#?}");
        calls.into_iter().next().expect("one call")
    }
}

impl EstateClient for Recorder {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        self.calls
            .lock()
            .expect("the recorder is not poisoned")
            .push(request.clone());
        Ok(EstateResponse {
            status: self.status,
            body: self.body.clone(),
            retry_after_ms: None,
        })
    }
}

/// Fails the test if it is called at all, for the cases whose point is that nothing is sent.
struct NoCalls;

impl EstateClient for NoCalls {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        panic!(
            "the connector called {} {} and this case allows no call",
            request.method, request.path
        );
    }
}

fn action_of(request: &EstateRequest) -> String {
    request
        .body
        .as_ref()
        .and_then(|body| body.get("Action"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

#[test]
fn every_recorded_case_replays() {
    let fixtures = all_fixtures();
    assert!(!fixtures.is_empty(), "there are fixtures to replay");
    for fixture in &fixtures {
        if let Err(report) = fixtures::run(&AwsIam, fixture) {
            panic!("{}: {}\n  {report}", fixture.case, fixture.note);
        }
    }
}

#[test]
fn the_cases_the_shared_test_set_asks_for_are_all_present() {
    let missing = fixtures::missing_required_cases(&all_fixtures());
    assert!(missing.is_empty(), "missing required cases: {missing:?}");
}

#[test]
fn every_case_says_why_it_exists() {
    for fixture in all_fixtures() {
        assert_eq!(
            fixture.connector, "aws-iam/1",
            "{}: connector",
            fixture.case
        );
        assert_eq!(
            fixture.request.estate, "aws-iam",
            "{}: estate",
            fixture.case
        );
        assert!(
            !fixture.note.trim().is_empty(),
            "{}: the note is read out when the case fails",
            fixture.case
        );
    }
}

/// A connector whose restore path is never exercised is a connector that cannot be undone,
/// and the undo is the whole reason these levers were chosen over their neighbours.
#[test]
fn every_declared_action_has_at_least_one_recorded_case() {
    let declaration = AwsIam.declaration();
    let recorded: Vec<String> = all_fixtures()
        .iter()
        .map(|fixture| fixture.request.action.clone())
        .collect();
    let mut missing = Vec::new();
    for action in &declaration.actions {
        if !recorded.contains(&action.action) {
            missing.push(action.action.clone());
        }
    }
    assert!(
        missing.is_empty(),
        "these actions have no recorded case of their own: {missing:?}"
    );
}

/// Four states exist and an operator reads each one differently, so each has a case.
#[test]
fn every_read_back_state_is_exercised_by_a_recorded_case() {
    let mut seen: Vec<ProbeState> = Vec::new();
    for fixture in all_fixtures() {
        if let Some(expected) = &fixture.expect_probe {
            if !seen.contains(&expected.state) {
                seen.push(expected.state);
            }
        }
    }
    for state in [
        ProbeState::ConfirmedAbsent,
        ProbeState::StillPresent,
        ProbeState::Unavailable,
        ProbeState::NotSupported,
    ] {
        assert!(seen.contains(&state), "no recorded case ends in {state:?}");
    }
}

#[test]
fn no_recorded_case_holds_a_credential() {
    for fixture in all_fixtures() {
        let text = serde_json::to_string(&fixture).expect("a fixture serialises");
        let lowered = text.to_ascii_lowercase();
        for forbidden in ["authorization", "x-amz-security-token", "secretaccesskey"] {
            assert!(
                !lowered.contains(forbidden),
                "{} carries {forbidden:?}. The connector holds no credential, so no \
                 recording of it should either",
                fixture.case
            );
        }
    }
}

/// The exact bytes of the deny. A test that only checked for the word Deny would pass on a
/// document that denied one action, or named a resource, or carried an Allow beside it.
#[test]
fn the_unconditional_deny_is_exactly_these_bytes() {
    let client = Recorder::ok();
    let outcome = AwsIam.execute(&client, &step("deny_all", json!({"role_name": ROLE})));
    assert_eq!(outcome.state, StepState::Succeeded);
    let call = client.only_call();
    assert_eq!(call.method, "POST");
    assert_eq!(call.path, "/iam/");
    let body = call.body.expect("the call carries a body");
    assert_eq!(body["Action"], "PutRolePolicy");
    assert_eq!(body["RoleName"], ROLE);
    assert_eq!(body["PolicyName"], DENY_ALL_POLICY);
    assert_eq!(
        body["PolicyDocument"].as_str().expect("a document"),
        r#"{"Version":"2012-10-17","Statement":[{"Sid":"ProvaneoOffSwitchDenyAll","Effect":"Deny","Action":["*"],"Resource":["*"]}]}"#
    );
}

/// The session deny carries the cutoff the signed plan named, tests exactly one condition
/// key, and tests it with `DateLessThan`. `DateGreaterThan` here would deny every session
/// issued after the cutoff instead, which is the opposite of what the step is for.
#[test]
fn the_session_deny_carries_the_cutoff_the_plan_named() {
    let client = Recorder::ok();
    let outcome = AwsIam.execute(
        &client,
        &step(
            "deny_sessions_before",
            json!({"role_name": ROLE, "issued_before": CUTOFF}),
        ),
    );
    assert_eq!(outcome.state, StepState::Succeeded);
    let body = client.only_call().body.expect("a body");
    assert_eq!(body["PolicyName"], DENY_SESSIONS_POLICY);
    let document: Value =
        serde_json::from_str(body["PolicyDocument"].as_str().expect("a document"))
            .expect("the document is JSON");
    let statement = &document["Statement"][0];
    assert_eq!(statement["Effect"], "Deny");
    let condition = statement["Condition"].as_object().expect("one condition");
    assert_eq!(condition.len(), 1, "exactly one condition operator");
    let date_less_than = condition["DateLessThan"]
        .as_object()
        .expect("DateLessThan, not DateGreaterThan");
    assert_eq!(date_less_than.len(), 1, "exactly one condition key");
    assert_eq!(date_less_than["aws:TokenIssueTime"], CUTOFF);
}

/// Our two policy names are our own. A connector that wrote to the name the AWS console
/// uses would overwrite whatever an operator had put there, and a connector that deleted it
/// would lift a deny somebody else had chosen to leave in place.
#[test]
fn nothing_touches_a_policy_this_connector_did_not_write() {
    for (action, params) in every_action() {
        let client = Recorder::ok();
        AwsIam.execute(&client, &step(action, params));
        for call in client.calls() {
            let Some(body) = call.body.as_ref() else {
                continue;
            };
            if let Some(name) = body.get("PolicyName").and_then(Value::as_str) {
                assert!(
                    name == DENY_ALL_POLICY || name == DENY_SESSIONS_POLICY,
                    "{action} named the policy {name:?}, which this connector did not write"
                );
            }
            if let Some(arn) = body.get("PolicyArn").and_then(Value::as_str) {
                assert_eq!(
                    arn, DENY_ALL_MANAGED_POLICY,
                    "{action} attached a managed policy we did not choose"
                );
            }
        }
    }
}

/// Every lever here was chosen over a neighbour that destroys something. This walks all of
/// them and asserts that the destructive neighbour is never the call that goes out.
#[test]
fn no_action_makes_a_call_aws_cannot_undo() {
    // Each one takes something away that cannot be put back: a deleted key cannot be
    // recreated, a detached or deleted policy is the only record of what the role could do,
    // and a deactivated MFA device is a protection rather than an access.
    let destructive = [
        "DeleteAccessKey",
        "DeleteRole",
        "DeleteUser",
        "DetachRolePolicy",
        "DeactivateMFADevice",
        "UpdateAssumeRolePolicy",
        "DeleteProfile",
        "DeleteTrustAnchor",
    ];
    for (action, params) in every_action() {
        // Answer the first call with the quota error so that the fallback path is walked too.
        let client = Recorder::answering(
            409,
            json!({"Error": {"Code": "LimitExceeded", "Message": "Maximum policy size of 10240 bytes exceeded for role"}}),
        );
        AwsIam.execute(&client, &step(action, params.clone()));
        let probe_client = Recorder::ok();
        AwsIam.probe(&probe_client, &step(action, params.clone()));
        let mut calls = client.calls();
        calls.append(&mut probe_client.calls());
        for call in calls {
            let operation = action_of(&call);
            assert!(
                !destructive.contains(&operation.as_str()),
                "{action} called {operation}, which AWS cannot undo"
            );
            // The REST lever is a path rather than a named operation.
            assert!(
                !call.method.eq_ignore_ascii_case("DELETE"),
                "{action} sent DELETE {}",
                call.path
            );
        }
    }
}

/// `DeleteRolePolicy` appears in this connector only as the undo of a deny. It is the one
/// call here whose name sounds destructive, so it is pinned to the two actions that are
/// allowed to make it.
#[test]
fn only_the_two_restore_actions_delete_a_policy() {
    for (action, params) in every_action() {
        let client = Recorder::ok();
        AwsIam.execute(&client, &step(action, params));
        for call in client.calls() {
            if action_of(&call) == "DeleteRolePolicy" {
                assert!(
                    action == "allow_role" || action == "allow_sessions_before",
                    "{action} deleted a role policy"
                );
            }
        }
    }
}

/// The managed policy is attached when a role has no room for another inline policy, and in
/// no other circumstance. Attaching it for any other refusal would change a role's
/// attachments on the strength of an error that had nothing to do with room.
#[test]
fn the_managed_policy_fallback_fires_only_for_one_action_and_one_error() {
    let quota = json!({"Error": {"Code": "LimitExceeded", "Message": "Maximum policy size of 10240 bytes exceeded"}});
    // The one case it does fire for.
    let client = Recorder::answering(409, quota.clone());
    AwsIam.execute(&client, &step("deny_all", json!({"role_name": ROLE})));
    let calls = client.calls();
    assert_eq!(calls.len(), 2, "the deny and then the fallback");
    assert_eq!(action_of(&calls[1]), "AttachRolePolicy");

    // The same error on any other action attaches nothing.
    for (action, params) in every_action() {
        if action == "deny_all" {
            continue;
        }
        let client = Recorder::answering(409, quota.clone());
        AwsIam.execute(&client, &step(action, params));
        for call in client.calls() {
            assert_ne!(
                action_of(&call),
                "AttachRolePolicy",
                "{action} fell back to the managed policy"
            );
        }
    }

    // Every other refusal on the deny itself attaches nothing either.
    for (status, code) in [
        (403, "AccessDenied"),
        (400, "Throttling"),
        (404, "NoSuchEntity"),
        (400, "MalformedPolicyDocument"),
        (503, "ServiceUnavailable"),
    ] {
        let client = Recorder::answering(status, json!({"Error": {"Code": code}}));
        AwsIam.execute(&client, &step("deny_all", json!({"role_name": ROLE})));
        assert_eq!(
            client.calls().len(),
            1,
            "{code} made the deny fall back to the managed policy"
        );
    }
}

/// The one sentence this estate could tell a lie with. The policy can be read back, which
/// proves it is stored; nothing AWS publishes shows a region enforcing it. So the check for
/// both deny actions answers that it is not supported, whatever the estate would have said.
#[test]
fn the_check_for_a_deny_can_never_say_the_access_is_gone() {
    for action in ["deny_all", "deny_sessions_before"] {
        let request = step(action, json!({"role_name": ROLE, "issued_before": CUTOFF}));
        // NoCalls, because the honest answer here is reached without asking AWS at all.
        let outcome = AwsIam.probe(&NoCalls, &request);
        assert_eq!(
            outcome.state,
            ProbeState::NotSupported,
            "{action} answered something other than not_supported"
        );
        let said = outcome.detail.message.unwrap_or_default();
        assert!(
            said.contains("stored") && said.contains("enforc"),
            "{action} does not say why: {said}"
        );
    }
}

/// A step and its undo are built by the same code path, so a restore plan that runs the undo
/// forward issues the identical call. This is what keeps the two from drifting apart.
#[test]
fn the_undo_is_the_same_call_the_restore_action_makes() {
    let declaration = AwsIam.declaration();
    for (action, params) in every_action() {
        let compensation = declaration
            .action(action)
            .and_then(|a| a.compensation.clone())
            .unwrap_or_else(|| panic!("{action} declares no compensation"));

        let undoing = Recorder::ok();
        let outcome = AwsIam.compensate(&undoing, &step(action, params.clone()));
        assert!(outcome.is_some(), "{action} compensated with nothing");

        let forward = Recorder::ok();
        AwsIam.execute(&forward, &step(&compensation, params.clone()));

        assert_eq!(
            undoing.calls(),
            forward.calls(),
            "undoing {action} is not the same call as running {compensation} forward"
        );
    }
}

/// Running the same step twice sends the same call twice and reaches the same verdict.
/// IAM's `PutRolePolicy` and `UpdateAccessKey` are writes of a desired state rather than
/// changes to it, which is why a replayed plan is safe here.
#[test]
fn running_a_step_twice_sends_the_same_call_twice() {
    for (action, params) in every_action() {
        let first = Recorder::ok();
        let one = AwsIam.execute(&first, &step(action, params.clone()));
        let second = Recorder::ok();
        let two = AwsIam.execute(&second, &step(action, params.clone()));
        assert_eq!(first.calls(), second.calls(), "{action}: the call changed");
        assert_eq!(one.state, two.state, "{action}: the verdict changed");
    }
}

/// A plan that arrives without a parameter is refused before anything is sent, for every
/// action. Nothing is guessed and nothing is sent on a guess.
#[test]
fn a_missing_parameter_is_refused_before_any_call() {
    for (action, _) in every_action() {
        let outcome = AwsIam.execute(&NoCalls, &step(action, json!({})));
        assert_eq!(outcome.state, StepState::Failed, "{action}");
        assert_eq!(
            outcome.reason,
            Some(Reason::InvalidRequest),
            "{action}: a plan missing a parameter is an invalid request"
        );
    }
}

/// An action this connector does not declare is refused rather than guessed at, so a plan
/// compiled against a newer connector cannot make an older one improvise.
#[test]
fn an_action_this_connector_does_not_declare_is_refused() {
    let outcome = AwsIam.execute(
        &NoCalls,
        &step("delete_access_key", json!({"role_name": ROLE})),
    );
    assert_eq!(outcome.state, StepState::Failed);
    assert_eq!(outcome.reason, Some(Reason::InvalidRequest));
}

#[test]
fn the_declaration_passes_its_own_check_and_survives_a_round_trip() {
    let declaration = AwsIam.declaration();
    declaration.check().expect("the declaration is sound");
    assert_eq!(declaration.connector, "aws-iam/1");
    assert_eq!(declaration.estate, "aws-iam");
    assert_eq!(
        declaration.restore,
        vec![
            "activate_access_key".to_string(),
            "enable_roles_anywhere_profile".to_string(),
            "allow_role".to_string(),
            "allow_sessions_before".to_string(),
        ]
    );
    let json = serde_json::to_string(&declaration).expect("serialises");
    let round_tripped: Declaration = serde_json::from_str(&json).expect("deserialises");
    round_tripped.check().expect("still sound");
    assert_eq!(round_tripped.actions.len(), declaration.actions.len());
}

/// The two stages this estate takes part in, and the order inside stage three. The
/// unconditional deny is the step that switches the agent off; the session deny on its own
/// slows an agent down until its next credential refresh.
#[test]
fn the_stages_are_the_ones_the_plan_contract_names() {
    let declaration = AwsIam.declaration();
    for action in &declaration.actions {
        let expected = match action.action.as_str() {
            "deactivate_access_key"
            | "activate_access_key"
            | "disable_roles_anywhere_profile"
            | "enable_roles_anywhere_profile" => 1,
            _ => 3,
        };
        assert_eq!(action.stage, expected, "{}: stage", action.action);
    }
}

/// A mock is not an account. This stays until a run against a real AWS account passes, and
/// the only thing that changes it is that run.
#[test]
fn aws_says_available_and_the_run_behind_it_is_named_in_the_source() {
    // This test held AWS at ComingSoon through a green mock run, which is what it was for.
    // It was changed on 27 December 2026, after the live test passed against a real
    // account: the deny stored and read back, a key deactivated and reported inactive by
    // AWS, the session cutoff document compared, and the inline budget fallback taken for
    // the first time.
    //
    // Changing this line alone does not move the status, and moving the status alone does
    // not satisfy `only_a_live_tested_connector_says_it_is_available` in conformance.rs.
    assert_eq!(AwsIam.declaration().status, Status::Available);

    // What the run did not cover, asserted rather than only written in a comment, so that
    // nobody reads "available" as "every action has been seen to work". Roles Anywhere was
    // not exercised at all, because nothing in reach implements it.
    let declaration = AwsIam.declaration();
    for action in [
        "disable_roles_anywhere_profile",
        "enable_roles_anywhere_profile",
    ] {
        assert!(
            declaration.actions.iter().any(|a| a.action == action),
            "{action} is still declared and is still proved by recorded cases alone"
        );
    }

    // And neither deny names a probe, because AWS publishes no call that says whether a
    // deny is being applied yet and states no bound on how long it takes. The live run
    // changed nothing here: it showed the policy stored, never a call refused by it. If
    // somebody adds a probe to either of these, this fails, which is the intention.
    for action in ["deny_all", "deny_sessions_before"] {
        let declared = declaration
            .actions
            .iter()
            .find(|a| a.action == action)
            .unwrap_or_else(|| panic!("{action} is declared"));
        assert_eq!(
            declared.probe, None,
            "{action} names a probe, and nothing AWS publishes confirms that a deny is \
             being applied"
        );
    }
}
