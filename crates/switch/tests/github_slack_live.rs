//! The live tests. Every one of them is `#[ignore]`, so an ordinary `cargo test` never
//! touches a real account.
//!
//! These are the tests that turn a connector from "coming soon" into "available". Passing
//! the shared test set does not, because the shared test set proves our code and not
//! GitHub's or Slack's API.
//!
//! Run them by name, against a throwaway account, with a filled-in settings file:
//!
//! ```text
//! export PROVANEO_SWITCH_SETTINGS=~/.provaneo/switch-connectors.toml
//! cargo test -p recorder-switch --features live -- --ignored --nocapture
//! ```
//!
//! With no settings file a live test reports itself as skipped rather than failing, so a
//! developer with no accounts can still run the whole suite. `GITHUB-LIVE-TEST.md` has the
//! numbered steps for setting one up, including which of them cannot be undone.

#![cfg(feature = "live")]

use recorder_switch::connector::{Connector, EstateClient, EstateRequest};
use recorder_switch::connectors::github::{self, Github};
use recorder_switch::connectors::slack::Slack;
use recorder_switch::estates::{GithubClient, Settings, SlackClient};
use recorder_switch::step::{Outcome, ProbeState, Reason, StepRequest, StepState};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the revocation test once Slack has killed the bot token, and read by the uninstall
/// test, which needs that same token alive.
///
/// The live probe in front of the uninstall is not enough on its own. Slack's `auth.test` went
/// on accepting a token it had just revoked for long enough that the probe reported
/// `StillPresent` and the uninstall then came back `Skipped` with `account_inactive`, which
/// reads as a defect in the connector rather than as two tests sharing one credential. A flag
/// set in the same process cannot lag.
static BOT_TOKEN_REVOKED: AtomicBool = AtomicBool::new(false);

/// The settings, or a printed line saying which of these tests did not run and why. A
/// missing settings file is not a failure: it is a developer who has no test account, and
/// the suite must stay runnable for them.
fn settings() -> Option<Settings> {
    match Settings::from_environment() {
        Some(Ok(settings)) => Some(settings),
        Some(Err(error)) => {
            println!("skipped: the settings file could not be read: {error}");
            None
        }
        None => {
            println!(
                "skipped: PROVANEO_SWITCH_SETTINGS names no settings file. \
                 See GITHUB-LIVE-TEST.md."
            );
            None
        }
    }
}

/// One step, shaped as the executor would hand it over. The plan and stage fields are the
/// values the compiler would have put there; nothing in a connector reads them, and they are
/// filled in rather than left out so that a printed step reads like a real one.
fn step(estate: &str, connector: &str, stage: u8, action: &str, params: Value) -> StepRequest {
    StepRequest {
        plan_id: "live-test".into(),
        step_id: format!("live-{action}"),
        stage,
        estate: estate.into(),
        estate_instance: None,
        connector: connector.into(),
        action: action.to_string(),
        params: params.as_object().cloned().unwrap_or_default(),
        idempotency_key: format!("live-{action}"),
    }
}

fn github_step(action: &str, params: Value) -> StepRequest {
    let stage = if action == github::ACTION_READ { 5 } else { 4 };
    step("github", "github/1", stage, action, params)
}

fn slack_step(stage: u8, action: &str, params: Value) -> StepRequest {
    step("slack", "slack/1", stage, action, params)
}

fn say(label: &str, outcome: &Outcome) {
    println!("{label}: {:?} {:?}", outcome.state, outcome.detail);
}

/// The test that makes GitHub available.
///
/// It suspends a real installation and then unsuspends it, and between those two steps the
/// app genuinely cannot act: GitHub issues it no further installation access tokens, and
/// its API calls and webhook deliveries for that account stop. Run it only against a test
/// app and a throwaway repository. A run that stops part way leaves the installation
/// suspended, and the last step of `GITHUB-LIVE-TEST.md` says how to lift that by hand.
#[test]
#[ignore = "touches a real GitHub account"]
fn github_suspends_and_unsuspends_a_real_installation() {
    let Some(settings) = settings() else { return };
    let Some(github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    let client = GithubClient::new(&github_settings).expect("a client");
    let connector = Github::new();
    let params = json!({ "installation_id": github_settings.test_installation_id });

    // Read first, so that a run against an installation somebody already suspended is
    // visible as that rather than as a confusing result three steps later.
    let before = connector.probe(
        &client,
        &github_step(github::ACTION_SUSPEND, params.clone()),
    );
    println!("before: {:?} {:?}", before.state, before.observed);
    assert_eq!(
        before.state,
        ProbeState::StillPresent,
        "the installation must be live before the test suspends it"
    );

    let suspended = connector.execute(
        &client,
        &github_step(github::ACTION_SUSPEND, params.clone()),
    );
    say("suspend", &suspended);
    assert_eq!(suspended.state, StepState::Succeeded);

    let after = connector.probe(
        &client,
        &github_step(github::ACTION_SUSPEND, params.clone()),
    );
    println!("after: {:?} {:?}", after.state, after.observed);
    assert_eq!(
        after.state,
        ProbeState::ConfirmedAbsent,
        "GitHub reports a suspension timestamp once the installation is suspended"
    );

    // Put it back. This is the half of the test that matters most, because the half above
    // left a real installation unable to act.
    let unsuspended = connector.execute(
        &client,
        &github_step(github::ACTION_UNSUSPEND, params.clone()),
    );
    say("unsuspend", &unsuspended);
    assert_eq!(
        unsuspended.state,
        StepState::Succeeded,
        "the installation is still suspended: lift it by hand, see GITHUB-LIVE-TEST.md"
    );

    let restored = connector.probe(&client, &github_step(github::ACTION_SUSPEND, params));
    println!("restored: {:?} {:?}", restored.state, restored.observed);
    assert_eq!(restored.state, ProbeState::StillPresent);
}

/// Suspending twice must read as a success twice, because a step must withstand being
/// called again with the same idempotency key and a runner that retried would do exactly
/// this.
#[test]
#[ignore = "touches a real GitHub account"]
fn github_suspending_twice_is_two_successes() {
    let Some(settings) = settings() else { return };
    let Some(github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    let client = GithubClient::new(&github_settings).expect("a client");
    let connector = Github::new();
    let params = json!({ "installation_id": github_settings.test_installation_id });

    let first = connector.execute(
        &client,
        &github_step(github::ACTION_SUSPEND, params.clone()),
    );
    say("suspend", &first);
    let second = connector.execute(
        &client,
        &github_step(github::ACTION_SUSPEND, params.clone()),
    );
    say("suspend again", &second);
    let unsuspended = connector.execute(&client, &github_step(github::ACTION_UNSUSPEND, params));
    say("unsuspend", &unsuspended);

    assert_eq!(first.state, StepState::Succeeded);
    assert_eq!(second.state, StepState::Succeeded);
    assert_eq!(
        unsuspended.state,
        StepState::Succeeded,
        "the installation is still suspended: lift it by hand, see GITHUB-LIVE-TEST.md"
    );
}

/// Reads the real installation and changes nothing. Run this first.
///
/// It exists because the 404 test below was doing a job it cannot do. That one asks about an
/// installation nobody has and gets a 404, and a wrong key, a wrong issuer and a sound key
/// all reach the same `Unavailable` branch from there, so it cannot tell a configuration
/// fault from a missing installation. This one can: it reads an installation the app really
/// does have, so an answer at all proves the app authenticated, and the state it reports is
/// the state the installation is in before anything touches it.
///
/// That matters for a second reason. A run that stops part way leaves the installation
/// suspended, and the only honest way to know what a previous run left behind is to read it
/// without changing it.
///
/// Written after the 25 December 2026 live run and not part of it, so this test itself has
/// not yet been run against a live account. It reads and changes nothing, so the next GitHub
/// live run should run it first and this note should go once it has.
#[test]
#[ignore = "reads a real GitHub account and changes nothing"]
fn github_reads_the_real_installation_back_without_changing_it() {
    let Some(settings) = settings() else { return };
    let Some(github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    let client = GithubClient::new(&github_settings).expect("a client");
    let connector = Github::new();
    let params = json!({ "installation_id": github_settings.test_installation_id });

    let probe = connector.probe(&client, &github_step(github::ACTION_SUSPEND, params));
    println!("state now: {:?} {:?}", probe.state, probe.observed);
    assert_ne!(
        probe.state,
        ProbeState::Unavailable,
        "the app could not read its own installation, so the key, the issuer or the \
         installation id is wrong. That is configuration and not anything of GitHub's, and \
         no destructive test should be run until it is fixed"
    );
    assert_ne!(
        probe.state,
        ProbeState::NotSupported,
        "this estate does read an installation back"
    );
    if probe.state == ProbeState::ConfirmedAbsent {
        println!(
            "note: this installation is suspended right now. If a previous run stopped part \
             way, that is what left it, and the app cannot act until it is unsuspended."
        );
    }
}

/// A read of an installation this app cannot see must come back as a skip and never as a
/// confirmation. GitHub answers 404, and rounding a 404 up to "it is gone" is the single
/// mistake this whole component exists to avoid.
///
/// This proves nothing about whether the app authenticated. A sound key and a wrong one both
/// end in `Unavailable` here, so the test above is the one that answers that question.
#[test]
#[ignore = "touches a real GitHub account"]
fn github_reports_an_installation_it_cannot_see_as_absent_and_not_as_confirmed() {
    let Some(settings) = settings() else { return };
    let Some(github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    let client = GithubClient::new(&github_settings).expect("a client");
    let connector = Github::new();
    // An id no app of ours has an installation under. Numeric, so it reaches the path.
    let params = json!({ "installation_id": "1" });

    let read = connector.execute(&client, &github_step(github::ACTION_READ, params.clone()));
    say("read", &read);
    assert_eq!(read.state, StepState::Skipped);

    let probe = connector.probe(&client, &github_step(github::ACTION_SUSPEND, params));
    println!("probe: {:?} {:?}", probe.state, probe.observed);
    assert_eq!(
        probe.state,
        ProbeState::Unavailable,
        "a read that was not made is never a confirmation"
    );
}

/// `DELETE /installation/token` revokes the token it is called with, so this runs only
/// where the settings hold one. It cannot be undone: the token is gone and a new one is a
/// new one, minted by the broker.
#[test]
#[ignore = "touches a real GitHub account and cannot be undone"]
fn github_revokes_the_installation_token_this_runner_holds() {
    let Some(settings) = settings() else { return };
    let Some(github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    if github_settings.installation_token.is_none() {
        println!("skipped: the settings file names no installation_token, so nothing to revoke.");
        return;
    }
    let client = GithubClient::new(&github_settings).expect("a client");
    let connector = Github::new();
    let params = json!({ "installation_id": github_settings.test_installation_id });

    let revoked = connector.execute(&client, &github_step(github::ACTION_REVOKE_TOKENS, params));
    say("revoke", &revoked);
    assert!(
        matches!(revoked.state, StepState::Succeeded | StepState::Skipped),
        "GitHub either revoked the token or had nothing to revoke"
    );
}

/// A credential the client does not hold must say so and must not read as an outage of
/// GitHub's. This is the one live test that needs no account at all, which is why it is the
/// only one whose name says so.
#[test]
#[ignore = "runs without an account but is grouped with the live tests"]
fn github_names_a_credential_it_does_not_hold() {
    let Some(settings) = settings() else { return };
    let Some(mut github_settings) = settings.github else {
        println!("skipped: the settings file has no [github] section.");
        return;
    };
    github_settings.installation_token = None;
    let client = GithubClient::new(&github_settings).expect("a client");

    let request =
        EstateRequest::new("DELETE", "/installation/token").with_credential("installation_token");
    let error = client.call(&request).expect_err("no such credential");
    println!("{}", error.message);
    assert!(error.message.contains("installation_token"));
    assert!(error.message.contains("configuration, not an outage"));
}

/// Slack's read-back on a token that still works, which must never be written up as a
/// confirmation of anything. `auth.test` needs no scope and changes nothing, so this is the
/// one Slack live test that reads without withdrawing.
#[test]
#[ignore = "touches a real Slack workspace"]
fn slack_reads_a_bot_token_back_as_still_present() {
    let Some(settings) = settings() else { return };
    let Some(slack_settings) = settings.slack else {
        println!("skipped: the settings file has no [slack] section.");
        return;
    };
    let client = SlackClient::new(&slack_settings);
    let connector = Slack::new();

    let probe = connector.probe(&client, &slack_step(4, "revoke_bot_token", json!({})));
    println!("auth.test: {:?} {:?}", probe.state, probe.observed);
    assert_eq!(
        probe.state,
        ProbeState::StillPresent,
        "a token that still works is still present, which is not a confirmation"
    );
}

/// `apps.uninstall` is the method that will be blamed on the connector if the client gets
/// it wrong: the token alone gets HTTP 200 with `bad_client_secret`, which the connector
/// reports faithfully as `invalid_request`. This test proves the three values went
/// together, by the fact that Slack did not answer that.
///
/// It uninstalls the app from the workspace, and reinstalling is a manual step. Run it only
/// against a workspace created for this test.
///
/// ONE APP PROVES ONE OF THESE TWO, NEVER BOTH. This test and
/// `slack_revokes_a_real_bot_token_and_a_second_revoke_finds_nothing` each destroy the
/// credential the other needs, and a single settings file names a single app. Run them in
/// one pass against one app and whichever goes second finds a dead token. So this test
/// reads the token back first and says plainly that it did not run, rather than failing on
/// a credential a sibling test withdrew: a test that fails for a reason outside the thing
/// it is testing teaches a reader to ignore it. To prove this one, follow step 11a of
/// `SLACK-LIVE-TEST.md`: make a second app, put its token, client id and client secret in
/// the settings file, and run this test by name on its own.
#[test]
#[ignore = "uninstalls the app from a real Slack workspace and cannot be undone from here"]
fn slack_uninstalls_the_app_with_all_three_values() {
    let Some(settings) = settings() else { return };
    let Some(slack_settings) = settings.slack else {
        println!("skipped: the settings file has no [slack] section.");
        return;
    };
    if slack_settings.client_id.is_none() || slack_settings.client_secret.is_none() {
        println!("skipped: the settings file names no client_id and client_secret.");
        return;
    }
    if BOT_TOKEN_REVOKED.load(Ordering::SeqCst) {
        println!(
            "skipped: the revocation test has already withdrawn this token in this run, so \
             there is nothing left to uninstall. These two cannot share one app. Run this \
             test on its own against the second app in step 11a of SLACK-LIVE-TEST.md."
        );
        return;
    }
    let client = SlackClient::new(&slack_settings);
    let connector = Slack::new();

    let alive = connector.probe(&client, &slack_step(4, "revoke_bot_token", json!({})));
    if alive.state != ProbeState::StillPresent {
        println!(
            "skipped: the token in the settings file is no longer live ({:?}), so there is \
             nothing to uninstall and this proves nothing. See step 11a of \
             SLACK-LIVE-TEST.md for the second app this test needs.",
            alive.detail.code
        );
        return;
    }

    let outcome = connector.execute(&client, &slack_step(4, "uninstall_app", json!({})));
    say("apps.uninstall", &outcome);
    assert_ne!(
        outcome.detail.code.as_deref(),
        Some("bad_client_secret"),
        "the client sent the token without the matching client id and secret"
    );
    assert_eq!(
        outcome.state,
        StepState::Succeeded,
        "the token read back as live and the uninstall then found nothing. Where the code is \
         account_inactive or token_revoked, Slack accepted the token on auth.test after \
         killing it, so this app's token is spent and the test needs its own app"
    );
}

/// The test that makes Slack available, and the only one here that withdraws anything.
///
/// It runs the four steps `SLACK-LIVE-TEST.md` calls load bearing, in order: read the token
/// back and find it alive, revoke it, read it back and find Slack rejecting it, then revoke
/// it a second time and find the step **skipped** rather than succeeded a second time. The
/// last of those is the assertion the test exists for. A switch that reports a withdrawal
/// when there was nothing left to withdraw is worse than one that does nothing, because the
/// receipt then says an access was taken away that nobody held.
///
/// **This cannot be undone.** Slack kills the token, deactivates the bot user and drops it
/// out of every channel, and no Slack API puts any of that back. Run it only against a
/// workspace created for this and nothing else.
///
/// The guard before the revoke is the Okta lesson rather than a precaution in the abstract.
/// Three rounds were lost there to a refusal that meant the target was the wrong identity
/// and not that a permission was missing, so this test reads the target first, prints the
/// workspace and the bot it is about to switch off, and refuses to act at all unless the
/// workspace the token belongs to is the one the settings file names.
#[test]
#[ignore = "revokes a real Slack bot token, which cannot be undone"]
fn slack_revokes_a_real_bot_token_and_a_second_revoke_finds_nothing() {
    let Some(settings) = settings() else { return };
    let Some(slack_settings) = settings.slack else {
        println!("skipped: the settings file has no [slack] section.");
        return;
    };
    let Some(named_team) = slack_settings.test_team_id.clone() else {
        println!(
            "skipped: the settings file names no test_team_id. This test will not revoke a \
             token without being told which workspace it is allowed to touch."
        );
        return;
    };
    let client = SlackClient::new(&slack_settings);
    let connector = Slack::new();
    let request = slack_step(4, "revoke_bot_token", json!({}));

    let before = connector.probe(&client, &request);
    println!("before:  {:?} {:?}", before.state, before.observed);
    assert_eq!(
        before.state,
        ProbeState::StillPresent,
        "the token was not alive before the test began, so revoking it would prove nothing"
    );

    let team = before
        .observed
        .get("team_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    println!(
        "about to revoke the token of bot {} in workspace {}",
        before
            .observed
            .get("bot_id")
            .and_then(Value::as_str)
            .unwrap_or("unknown"),
        team
    );
    assert_eq!(
        team, named_team,
        "the token belongs to workspace {team} and the settings file names {named_team}. \
         Nothing was revoked. Check which app's token is in the file before running again"
    );

    assert!(
        connector.compensate(&client, &request).is_none(),
        "this action must declare no compensation: Slack cannot put a revoked token back, \
         and a connector that claims it can is the one thing a customer must never be told"
    );

    let revoked = connector.execute(&client, &request);
    say("auth.revoke", &revoked);
    assert_eq!(
        revoked.state,
        StepState::Succeeded,
        "the token was not withdrawn, so nothing below this line means anything"
    );
    assert_eq!(revoked.detail.code.as_deref(), Some("ok"));

    let after = connector.probe(&client, &request);
    println!("after:   {:?} {:?}", after.state, after.observed);
    assert_eq!(
        after.state,
        ProbeState::ConfirmedAbsent,
        "Slack still accepted the token after it was revoked"
    );

    let again = connector.execute(&client, &request);
    say("auth.revoke again", &again);
    assert_eq!(
        again.state,
        StepState::Skipped,
        "a second revocation found nothing to withdraw and must say so. Reporting it as \
         succeeded would put a withdrawal in the receipt that never happened"
    );
    assert_eq!(again.reason, Some(Reason::TargetAbsent));
    BOT_TOKEN_REVOKED.store(true, Ordering::SeqCst);

    println!(
        "\nThe bot is gone from every channel it was in and the app must be installed again \
         by hand. Anything it said is still there. That gap is the product's to state, not \
         to close."
    );
}
