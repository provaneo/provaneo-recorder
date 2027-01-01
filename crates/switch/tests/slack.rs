//! The recorded cases, replayed, and the declaration held to what the contract says about it.
//!
//! Every case asserts two things: what the connector concluded, and what it sent to get there.
//! The second is the half that matters most for an off switch. A connector that reached the
//! right verdict by calling a method nobody reviewed has done something to a customer's
//! workspace that nobody reviewed, so the harness matches each request against the recording,
//! credential name included, and reports a call that was made and a call that was skipped.

use recorder_switch::connector::{
    Connector, Declaration, EstateClient, EstateRequest, EstateResponse, Status, Unreachable,
};
use recorder_switch::connectors::slack::{credential, is_dead_token, reason_for, Slack};
use recorder_switch::fixtures::{self, Fixture};
use recorder_switch::step::{ProbeState, Reason, StepRequest, StepState};
use serde_json::{json, Map, Value};

fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/slack-1")
}

fn load_all() -> Vec<Fixture> {
    fixtures::load_directory(&fixtures_dir()).expect("the slack fixtures load")
}

fn step(action: &str, params: Value) -> StepRequest {
    StepRequest {
        plan_id: "rvp_01JQ8F3K2M4P6R8T0V2X4Z6B8D".into(),
        step_id: "rvs_01JQ8F3K2M0001".into(),
        stage: 4,
        estate: "slack".into(),
        estate_instance: Some("acme-workspace".into()),
        connector: "slack/1".into(),
        action: action.into(),
        params: params.as_object().cloned().unwrap_or_default(),
        idempotency_key: format!("sha256:{}", "0".repeat(64)),
    }
}

/// A client that answers every call the way Slack answers a refusal: HTTP 200 with `ok` false.
/// Used to prove that no path through `execute` reads such a body as a success.
struct AlwaysRefuses(&'static str);

impl EstateClient for AlwaysRefuses {
    fn call(&self, _request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        Ok(EstateResponse::ok(json!({ "ok": false, "error": self.0 })))
    }
}

#[test]
fn every_recorded_case_replays() {
    let fixtures = load_all();
    assert!(
        fixtures.len() >= 25,
        "the recorded set has shrunk: {}",
        fixtures.len()
    );
    let slack = Slack::new();
    for fixture in &fixtures {
        if let Err(report) = fixtures::run(&slack, fixture) {
            panic!("{}: {}\n  {}", fixture.case, report, fixture.note);
        }
    }
}

#[test]
fn the_six_required_cases_are_all_present() {
    assert_eq!(
        fixtures::missing_required_cases(&load_all()),
        Vec::<&str>::new()
    );
}

#[test]
fn every_case_says_why_it_exists() {
    for fixture in load_all() {
        assert!(
            !fixture.note.trim().is_empty(),
            "{} says nothing about why it exists",
            fixture.case
        );
        assert_eq!(fixture.connector, "slack/1", "{}", fixture.case);
        assert_eq!(fixture.request.estate, "slack", "{}", fixture.case);
    }
}

#[test]
fn the_declaration_passes_its_own_check_and_survives_a_round_trip() {
    let declaration = Slack::new().declaration();
    declaration.check().expect("declaration");
    let text = serde_json::to_string(&declaration).expect("declaration serialises");
    let back: Declaration = serde_json::from_str(&text).expect("declaration deserialises");
    back.check().expect("declaration after a round trip");
    assert_eq!(back.connector, declaration.connector);
    assert_eq!(back.status, declaration.status);
    assert_eq!(back.actions.len(), declaration.actions.len());
    for (before, after) in declaration.actions.iter().zip(back.actions.iter()) {
        assert_eq!(before.action, after.action);
        assert_eq!(before.reach, after.reach, "{}", before.action);
        assert_eq!(before.compensation, after.compensation, "{}", before.action);
        assert_eq!(before.probe, after.probe, "{}", before.action);
    }
}

#[test]
fn slack_says_available_and_the_run_behind_it_is_named_in_the_source() {
    // This test used to hold Slack at ComingSoon. It was changed on 27 December 2026, after
    // SLACK-LIVE-TEST.md steps 9 to 14 were run against a throwaway free workspace: the token
    // read back still present, `auth.revoke` withdrew it, the read-back saw Slack reject it,
    // and a second revocation came back skipped with target_absent rather than succeeding
    // twice.
    //
    // Changing this line alone does not move the status, and moving the status alone does not
    // satisfy `only_a_live_tested_connector_says_it_is_available` in conformance.rs. Both have
    // to be edited together by somebody who has read a run, which is the point of having two.
    assert_eq!(Slack::new().declaration().status, Status::Available);

    // What the run did not cover, asserted rather than only written in a comment, so that
    // nobody later reads "available" as "every action has been seen to work". These five were
    // proved by recorded cases alone: `uninstall_app` because revoking the token kills the one
    // credential a single app has, and the other four because they need an Enterprise Grid org.
    for action in [
        "uninstall_app",
        "restrict_app_install",
        "clear_app_resolution",
        "admin_uninstall_app",
        "reset_user_sessions",
    ] {
        assert!(
            Slack::new().declaration().action(action).is_some(),
            "{action} is declared and was not exercised live"
        );
    }
}

#[test]
fn the_declaration_says_what_the_contract_expects_of_it() {
    let declaration = Slack::new().declaration();
    assert_eq!(declaration.connector, "slack/1");
    assert_eq!(declaration.estate, "slack");
    assert_eq!(
        declaration.restore,
        vec!["clear_app_resolution".to_string()]
    );

    // Stage 1 for the restriction is deliberate: Slack's reference says restricting prevents
    // future installation and leaves the existing one alone, which is freeze_issuance. It is
    // also the only Slack pair that can be undone, so stage 1 is where the reversible work is.
    let restrict = declaration.action("restrict_app_install").unwrap();
    let clear = declaration.action("clear_app_resolution").unwrap();
    assert_eq!(restrict.stage, 1);
    assert_eq!(clear.stage, 1);
    assert_eq!(
        restrict.compensation.as_deref(),
        Some("clear_app_resolution")
    );
    assert_eq!(clear.compensation.as_deref(), Some("restrict_app_install"));

    assert_eq!(declaration.action("reset_user_sessions").unwrap().stage, 2);
    for action in ["revoke_bot_token", "uninstall_app", "admin_uninstall_app"] {
        assert_eq!(declaration.action(action).unwrap().stage, 4, "{action}");
    }

    // The withdrawals that cannot be undone say so by declaring no compensation at all, rather
    // than naming something that would not put the access back.
    for action in [
        "revoke_bot_token",
        "uninstall_app",
        "admin_uninstall_app",
        "reset_user_sessions",
    ] {
        assert!(
            declaration.action(action).unwrap().compensation.is_none(),
            "{action} claims a way back that Slack does not offer"
        );
    }

    // Slack honestly has three read-backs and each action names the one that answers for it.
    for (action, probe) in [
        ("revoke_bot_token", "read_token"),
        ("uninstall_app", "read_token"),
        ("admin_uninstall_app", "read_token"),
        ("restrict_app_install", "read_app_restriction"),
        ("clear_app_resolution", "read_app_restriction"),
        ("reset_user_sessions", "read_user_sessions"),
    ] {
        assert_eq!(
            declaration.action(action).unwrap().probe.as_deref(),
            Some(probe),
            "{action}"
        );
    }

    // reset_user_sessions carries team_id because its read-back cannot be made without it.
    assert!(declaration
        .action("reset_user_sessions")
        .unwrap()
        .params
        .contains(&"team_id".to_string()));

    for action in &declaration.actions {
        assert!(
            action.reach.len() > 80,
            "{}: the reach sentence has to say what is not reached as well",
            action.action
        );
    }
}

#[test]
fn every_declared_action_has_at_least_one_recorded_case() {
    let fixtures = load_all();
    for action in Slack::new().declaration().actions {
        assert!(
            fixtures
                .iter()
                .any(|f| f.request.action == action.action && f.expect.is_some()),
            "{} is declared and never executed in a recorded case",
            action.action
        );
    }
}

#[test]
fn each_read_back_is_exercised_by_a_recorded_case() {
    let fixtures = load_all();
    for action in [
        "revoke_bot_token",
        "restrict_app_install",
        "reset_user_sessions",
    ] {
        assert!(
            fixtures
                .iter()
                .any(|f| f.request.action == action && f.expect_probe.is_some()),
            "{action} declares a read-back that no recorded case reads"
        );
    }
}

#[test]
fn an_action_this_version_does_not_have_is_an_invalid_request() {
    let client = fixtures::FixtureClient::new(Vec::new());
    let outcome = Slack::new().execute(&client, &step("delete_the_workspace", json!({})));
    assert_eq!(outcome.state, StepState::Failed);
    assert_eq!(outcome.reason, Some(Reason::InvalidRequest));
    client
        .drained()
        .expect("an unknown action reached the estate");
}

#[test]
fn a_probe_this_version_does_not_have_is_not_supported_rather_than_confirmed() {
    let client = fixtures::FixtureClient::new(Vec::new());
    let probe = Slack::new().probe(&client, &step("read_everything", json!({})));
    assert_eq!(probe.state, ProbeState::NotSupported);
    client
        .drained()
        .expect("an unknown probe reached the estate");
}

#[test]
fn an_action_with_no_compensation_offers_none_rather_than_a_near_miss() {
    let client = fixtures::FixtureClient::new(Vec::new());
    let slack = Slack::new();
    for action in [
        "revoke_bot_token",
        "uninstall_app",
        "admin_uninstall_app",
        "reset_user_sessions",
        "delete_the_workspace",
    ] {
        assert!(
            slack
                .compensate(&client, &step(action, json!({})))
                .is_none(),
            "{action} offered a compensation Slack does not have"
        );
    }
    client
        .drained()
        .expect("a compensation that does not exist reached the estate");
}

#[test]
fn an_ok_false_body_is_never_read_as_a_success() {
    // The case a connector that trusted the status line would get wrong on every permission
    // error a customer has. Slack says no with HTTP 200, so `ok` is read before anything else
    // on every method, and no path through execute may conclude otherwise.
    let slack = Slack::new();
    let params = json!({
        "app_id": "A0123ABCDE",
        "team_id": "T0123ABCDE",
        "team_ids": "T0123ABCDE",
        "slack_user_id": "W0123ABCDE"
    });
    for error in [
        "missing_scope",
        "not_an_admin",
        "invalid_auth",
        "feature_not_enabled",
        "internal_error",
        "a_string_slack_added_on_tuesday",
    ] {
        let client = AlwaysRefuses(error);
        for action in Slack::new().declaration().actions {
            let outcome = slack.execute(&client, &step(&action.action, params.clone()));
            assert_ne!(
                outcome.state,
                StepState::Succeeded,
                "{}: an ok false body with {error} was read as a success",
                action.action
            );
            assert_eq!(
                outcome.detail.code.as_deref(),
                Some(error),
                "{}: Slack's own word is the only part of the answer that says anything",
                action.action
            );
        }
    }
}

#[test]
fn no_recorded_case_holds_a_credential() {
    // The credential never enters this crate, so there is nothing here to redact. This case
    // stands anyway: a recording made from a live workspace would otherwise walk a real token
    // into the repository, and the proof that it did not should not rest on the interface alone.
    let shapes = [
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxe-",
        "xapp-",
        "xoxs-",
        "Bearer ",
        "authorization",
    ];
    let named = [credential::BOT, credential::ADMIN, credential::APP_CLIENT];
    for file in std::fs::read_dir(fixtures_dir()).expect("fixtures directory") {
        let path = file.expect("directory entry").path();
        if path.extension().is_some_and(|e| e != "json") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("fixture file");
        for shape in shapes {
            assert!(
                !text.contains(shape),
                "{} holds something credential shaped: {shape}",
                path.display()
            );
        }
        // A fixture names a credential and never carries one. The names are the connector's
        // own, so a case cannot invent a fourth and have nobody notice.
        let fixture: Value = serde_json::from_str(&text).expect("fixture parses");
        if let Some(exchanges) = fixture.get("exchanges").and_then(Value::as_array) {
            for exchange in exchanges {
                let Some(name) = exchange
                    .get("expect")
                    .and_then(|e| e.get("credential"))
                    .and_then(Value::as_str)
                else {
                    panic!("{}: a recorded call names no credential", path.display());
                };
                assert!(
                    named.contains(&name),
                    "{} names {name}, which this connector does not have",
                    path.display()
                );
            }
        }
    }
}

#[test]
fn a_recorded_call_carries_no_header_and_no_host() {
    // There is no HTTP here any more. A fixture that grew a header or a host would mean the
    // credential had found its way back into the half that must not hold it.
    for fixture in load_all() {
        for exchange in &fixture.exchanges {
            assert!(
                exchange.expect.path.starts_with("/api/"),
                "{}: {} is not a Slack Web API method path",
                fixture.case,
                exchange.expect.path
            );
            let encoded: Map<String, Value> = serde_json::from_value(
                serde_json::to_value(&exchange.expect).expect("request serialises"),
            )
            .expect("a request is an object");
            for key in encoded.keys() {
                assert!(
                    ["method", "path", "query", "body", "credential"].contains(&key.as_str()),
                    "{}: a recorded call carries {key}",
                    fixture.case
                );
            }
        }
    }
}

// The error mapping, tested on its own rather than only through the recorded cases. Slack
// answers almost everything with HTTP 200 and an error string, so this function is where the
// verdict for a customer's step actually comes from.

#[test]
fn target_absent_covers_the_already_gone() {
    for e in [
        "token_revoked",
        "account_inactive",
        "app_not_found",
        "no_resolution_found",
    ] {
        assert_eq!(reason_for(e), Reason::TargetAbsent, "{e}");
    }
}

#[test]
fn rate_limiting_is_its_own_reason() {
    assert_eq!(reason_for("ratelimited"), Reason::RateLimited);
    assert_eq!(reason_for("rate_limited"), Reason::RateLimited);
}

#[test]
fn refusals_are_not_permitted() {
    for e in [
        "missing_scope",
        "no_permission",
        "permission_denied",
        "team_access_not_granted",
        "not_allowed_token_type",
        "enterprise_is_restricted",
        "feature_not_enabled",
        "not_an_admin",
        "accesslimited",
    ] {
        assert_eq!(reason_for(e), Reason::NotPermitted, "{e}");
    }
}

#[test]
fn a_bad_credential_is_not_a_refusal() {
    for e in [
        "invalid_auth",
        "not_authed",
        "not_bearer_token",
        "token_expired",
    ] {
        assert_eq!(reason_for(e), Reason::NoCredential, "{e}");
    }
}

#[test]
fn app_identity_mismatches_are_our_request() {
    for e in [
        "bad_client_secret",
        "invalid_client_id",
        "client_id_token_mismatch",
    ] {
        assert_eq!(reason_for(e), Reason::InvalidRequest, "{e}");
    }
}

#[test]
fn workspace_state_is_a_conflict() {
    for e in [
        "can_not_uninstall",
        "must_revoke_access",
        "org_login_required",
        "team_added_to_org",
    ] {
        assert_eq!(reason_for(e), Reason::Conflict, "{e}");
    }
}

#[test]
fn argument_errors_are_invalid_requests() {
    for e in [
        "invalid_arguments",
        "invalid_form_data",
        "missing_argument",
        "too_many_teams",
        "specify_enterprise_or_teams",
        "cannot_reset_bot",
    ] {
        assert_eq!(reason_for(e), Reason::InvalidRequest, "{e}");
    }
}

#[test]
fn slacks_own_fault_is_internal_and_its_absence_is_unreachable() {
    assert_eq!(reason_for("internal_error"), Reason::Internal);
    assert_eq!(reason_for("fatal_error"), Reason::Internal);
    assert_eq!(reason_for("service_unavailable"), Reason::EstateUnreachable);
    assert_eq!(reason_for("request_timeout"), Reason::EstateUnreachable);
}

#[test]
fn an_error_nobody_has_read_is_internal_and_keeps_its_word() {
    assert_eq!(
        reason_for("some_string_slack_added_on_tuesday"),
        Reason::Internal
    );
}

#[test]
fn only_four_errors_mean_the_token_is_dead() {
    for e in [
        "invalid_auth",
        "token_revoked",
        "account_inactive",
        "token_expired",
    ] {
        assert!(is_dead_token(e), "{e}");
    }
    for e in [
        "ekm_access_denied",
        "missing_scope",
        "ratelimited",
        "internal_error",
        "not_authed",
    ] {
        assert!(!is_dead_token(e), "{e}");
    }
}
