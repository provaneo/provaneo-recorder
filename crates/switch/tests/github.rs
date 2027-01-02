//! The recorded cases, replayed, and the things a recording cannot prove.
//!
//! Every case asserts the requests the connector made as well as what it concluded. A
//! connector that reached the right verdict through the wrong endpoint has not passed, and on
//! this estate the wrong endpoint is a real risk: suspend and unsuspend are the same path with
//! a different method, so only a recording of the method catches a connector that restored
//! access when it was asked to withdraw it. The credential is recorded for the same reason:
//! two credentials exist on this estate and neither is accepted where the other belongs.

use recorder_switch::connector::{Connector, Declaration, Status};
use recorder_switch::connectors::github::Github;
use recorder_switch::fixtures;
use recorder_switch::step::{ProbeState, Reason, StepRequest, StepState};
use serde_json::{json, Map, Value};

fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("github-1")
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
        stage: 4,
        estate: "github".into(),
        estate_instance: Some("acme-org".into()),
        connector: "github/1".into(),
        action: action.into(),
        params,
        idempotency_key: format!("sha256:{}", "0".repeat(64)),
    }
}

/// A client that fails the test if it is used at all. For the cases whose whole point is that
/// the connector makes no call.
struct NoCalls;

impl recorder_switch::connector::EstateClient for NoCalls {
    fn call(
        &self,
        request: &recorder_switch::connector::EstateRequest,
    ) -> Result<recorder_switch::connector::EstateResponse, recorder_switch::connector::Unreachable>
    {
        panic!(
            "the connector called {} {} and this case allows no call",
            request.method, request.path
        );
    }
}

#[test]
fn every_recorded_case_replays() {
    let fixtures = all_fixtures();
    assert!(!fixtures.is_empty(), "there are fixtures to replay");
    let connector = Github::new();
    for fixture in &fixtures {
        if let Err(report) = fixtures::run(&connector, fixture) {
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
        assert_eq!(fixture.connector, "github/1", "{}: connector", fixture.case);
        assert_eq!(fixture.request.estate, "github", "{}: estate", fixture.case);
        assert!(
            !fixture.note.trim().is_empty(),
            "{}: the note is read out when the case fails",
            fixture.case
        );
    }
}

#[test]
fn the_declaration_passes_its_own_check() {
    let declaration = Github::new().declaration();
    declaration.check().expect("the declaration is sound");
    assert_eq!(declaration.connector, "github/1");
    assert_eq!(declaration.estate, "github");
    assert_eq!(
        declaration.restore,
        vec!["unsuspend_installation".to_string()]
    );

    // The PRD puts GitHub in stage 4, withdraw_application_access, and the verify stage is
    // generated from the probe, which is why the read is the one action declared at 5.
    for action in &declaration.actions {
        let expected = if action.action == "read_installation" {
            5
        } else {
            4
        };
        assert_eq!(action.stage, expected, "{}: stage", action.action);
        assert_eq!(
            action.params,
            vec!["installation_id".to_string()],
            "{}: params",
            action.action
        );
    }

    let suspend = declaration
        .action("suspend_installation")
        .expect("the real lever");
    assert_eq!(
        suspend.compensation.as_deref(),
        Some("unsuspend_installation")
    );
    assert_eq!(suspend.probe.as_deref(), Some("read_installation"));

    let unsuspend = declaration
        .action("unsuspend_installation")
        .expect("the restore path");
    assert_eq!(
        unsuspend.compensation.as_deref(),
        Some("suspend_installation")
    );
    assert_eq!(unsuspend.probe.as_deref(), Some("read_installation"));

    let read = declaration
        .action("read_installation")
        .expect("the read-back");
    assert_eq!(
        read.compensation, None,
        "a read changes nothing, so nothing goes back"
    );
    assert_eq!(read.probe, None);

    let revoke = declaration
        .action("revoke_installation_tokens")
        .expect("the token action");
    assert_eq!(
        revoke.compensation, None,
        "GitHub offers nothing that puts a revoked token back"
    );
    assert_eq!(
        revoke.probe, None,
        "GitHub offers no read-back for a revoked token"
    );
    // The sentence a reader gets has to say the narrow thing out loud.
    assert!(
        revoke.reach.contains("minted"),
        "the reach sentence names whose tokens it reaches"
    );
    assert!(
        suspend.reach.contains("does not reach"),
        "the reach sentence says what it does not reach as plainly as what it does"
    );
}

#[test]
fn the_declaration_survives_a_round_trip_through_json() {
    let declaration = Github::new().declaration();
    let json = serde_json::to_string(&declaration).expect("serialises");
    // The compiler reads this document as JSON and never imports connector code, so the
    // deserialised form is the one that has to hold up.
    let round_tripped: Declaration = serde_json::from_str(&json).expect("deserialises");
    round_tripped
        .check()
        .expect("still sound after a round trip");
    assert_eq!(round_tripped.status, declaration.status);
    assert_eq!(round_tripped.actions.len(), declaration.actions.len());
    for action in &declaration.actions {
        let same = round_tripped
            .action(&action.action)
            .unwrap_or_else(|| panic!("{} survived", action.action));
        assert_eq!(same.reach, action.reach, "{}: reach", action.action);
        assert_eq!(same.stage, action.stage, "{}: stage", action.action);
        assert_eq!(
            same.compensation, action.compensation,
            "{}: compensation",
            action.action
        );
        assert_eq!(same.probe, action.probe, "{}: probe", action.action);
    }
}

#[test]
fn the_status_is_available_because_a_live_account_has_been_used() {
    // Flipped on 25 December 2026, after a run against a test app on a throwaway repository
    // suspended and unsuspended a real installation and read both states back from GitHub.
    // Nothing else flips it: passing the shared test set proves our code and not GitHub's
    // API, which is why this assertion is written the long way round rather than against
    // whatever the declaration happens to say. If this connector is ever changed in a way
    // that has not been run against a live account again, this test is the thing that is
    // meant to be inconvenient.
    assert_eq!(Github::new().declaration().status, Status::Available);
    let json = serde_json::to_value(Github::new().declaration()).expect("serialises");
    assert_eq!(json["status"], "available");
}

#[test]
fn an_installation_id_that_is_not_a_number_never_reaches_a_path() {
    let connector = Github::new();
    for bad in [
        "../../user/repos",
        "72431905/suspended",
        "72431905/../../user/repos",
        "",
        "7243 1905",
        "72431905\n",
        "0x1234",
        "99999999999999999999999999",
    ] {
        for action in [
            "suspend_installation",
            "unsuspend_installation",
            "read_installation",
            "revoke_installation_tokens",
        ] {
            let outcome =
                connector.execute(&NoCalls, &step(action, json!({ "installation_id": bad })));
            assert_eq!(outcome.state, StepState::Failed, "{action} {bad:?}");
            assert_eq!(
                outcome.reason,
                Some(Reason::InvalidRequest),
                "{action} {bad:?}"
            );
        }
        // The read-back takes the same route: no usable identifier, no read, and nothing that
        // could be mistaken for a confirmation.
        let probe = connector.probe(
            &NoCalls,
            &step("suspend_installation", json!({ "installation_id": bad })),
        );
        assert_eq!(probe.state, ProbeState::Unavailable, "{bad:?}");
    }
}

#[test]
fn a_step_that_names_no_installation_is_refused_without_a_call() {
    let outcome = Github::new().execute(&NoCalls, &step("suspend_installation", json!({})));
    assert_eq!(outcome.state, StepState::Failed);
    assert_eq!(outcome.reason, Some(Reason::InvalidRequest));
}

#[test]
fn an_action_this_version_does_not_declare_is_refused_without_a_call() {
    let connector = Github::new();
    let request = step(
        "delete_the_organisation",
        json!({ "installation_id": "72431905" }),
    );
    let outcome = connector.execute(&NoCalls, &request);
    assert_eq!(outcome.state, StepState::Failed);
    assert_eq!(outcome.reason, Some(Reason::InvalidRequest));
    assert_eq!(outcome.detail.code.as_deref(), Some("unknown_action"));
    // Nor is there anything to put back for an action that was never performed.
    assert!(connector.compensate(&NoCalls, &request).is_none());
}

#[test]
fn only_the_reversible_pair_declares_a_compensation_and_only_it_returns_one() {
    let connector = Github::new();
    let declaration = connector.declaration();
    for action in ["read_installation", "revoke_installation_tokens"] {
        assert!(
            declaration
                .action(action)
                .expect("declared")
                .compensation
                .is_none(),
            "{action}: declares no compensation"
        );
        assert!(
            connector
                .compensate(
                    &NoCalls,
                    &step(action, json!({ "installation_id": "72431905" }))
                )
                .is_none(),
            "{action}: and returns none, so the executor records not_declared rather than a blank"
        );
    }
}

#[test]
fn the_probe_answers_not_supported_without_a_call_where_no_probe_is_declared() {
    let connector = Github::new();
    for action in ["read_installation", "revoke_installation_tokens"] {
        let probe = connector.probe(
            &NoCalls,
            &step(action, json!({ "installation_id": "72431905" })),
        );
        assert_eq!(probe.state, ProbeState::NotSupported, "{action}");
    }
}

#[test]
fn no_fixture_file_holds_a_credential() {
    let mut files: Vec<_> = std::fs::read_dir(fixtures_dir())
        .expect("a fixtures directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "there are fixture files");
    for path in files {
        let text = std::fs::read_to_string(&path).expect("readable");
        // A connector never held a credential, so a fixture cannot hold one by construction.
        // Proved anyway, because the construction is the kind of thing a later change breaks
        // quietly.
        for marker in [
            "ghp_",
            "github_pat_",
            "gho_",
            "ghu_",
            "ghr_",
            "ghs_",
            "BEGIN RSA",
            "BEGIN PRIVATE",
            "eyJhbGciOi",
            "Bearer ",
            "authorization",
        ] {
            assert!(!text.contains(marker), "{}: holds {marker}", path.display());
        }
        // The credential field names a credential and never carries one. These two names are
        // all this estate has.
        let fixture: Value = serde_json::from_str(&text).expect("json");
        for named in named_credentials(&fixture) {
            assert!(
                named == "app" || named == "installation_token",
                "{}: names the credential {named}, which this estate does not have",
                path.display()
            );
        }
    }
}

fn named_credentials(value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    match value {
        Value::Object(map) => {
            for (key, nested) in map {
                if key == "credential" {
                    if let Some(name) = nested.as_str() {
                        found.push(name.to_string());
                    }
                }
                found.extend(named_credentials(nested));
            }
        }
        Value::Array(items) => {
            for item in items {
                found.extend(named_credentials(item));
            }
        }
        _ => {}
    }
    found
}

#[test]
fn a_call_about_an_installation_asks_for_the_app_key_and_the_revoke_asks_for_the_token() {
    // The one thing a recording proves that nothing else does: which credential each call
    // needed. A connector that reached for the app's key where the installation token belongs
    // would be asking a customer for more than the act requires.
    let mut seen = std::collections::BTreeMap::new();
    for fixture in all_fixtures() {
        for exchange in &fixture.exchanges {
            seen.insert(
                (exchange.expect.method.clone(), exchange.expect.path.clone()),
                exchange.expect.credential.clone(),
            );
        }
        if let Some(compensation) = &fixture.compensation {
            for exchange in &compensation.exchanges {
                seen.insert(
                    (exchange.expect.method.clone(), exchange.expect.path.clone()),
                    exchange.expect.credential.clone(),
                );
            }
        }
    }
    for (method, path) in [
        ("PUT", "/app/installations/72431905/suspended"),
        ("DELETE", "/app/installations/72431905/suspended"),
        ("GET", "/app/installations/72431905"),
    ] {
        assert_eq!(
            seen.get(&(method.to_string(), path.to_string())),
            Some(&Some("app".to_string())),
            "{method} {path}"
        );
    }
    assert_eq!(
        seen.get(&("DELETE".to_string(), "/installation/token".to_string())),
        Some(&Some("installation_token".to_string())),
        "the revoke is authenticated with the very token it revokes"
    );
}
