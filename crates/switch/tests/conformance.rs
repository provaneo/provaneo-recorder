//! The shared connector test set.
//!
//! Every connector in the product passes the same cases before it is allowed in a plan,
//! and the suite fails if one of the six required cases is missing. A connector that has
//! only been written against an estate's documentation is a guess; a connector that
//! answers correctly to a rate limit, a permission refusal and a missing target is a
//! connector somebody can trigger during an incident.

use recorder_switch::connectors;
use recorder_switch::fixtures::{self, Fixture};
use std::path::{Path, PathBuf};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// Fixtures live in a directory named for the connector, with the slash the version
/// carries written as a dash.
fn directory_for(connector: &str) -> PathBuf {
    fixture_dir().join(connector.replace('/', "-"))
}

#[test]
fn every_connector_passes_the_shared_test_set() {
    let mut checked = 0;
    for connector in connectors::all() {
        let declaration = connector.declaration();
        let dir = directory_for(&declaration.connector);
        assert!(
            dir.is_dir(),
            "{} has no fixtures at {}. A connector with no fixtures does not go in a plan",
            declaration.connector,
            dir.display()
        );
        let fixtures = fixtures::load_directory(&dir).expect("fixtures load");
        let missing = fixtures::missing_required_cases(&fixtures);
        assert!(
            missing.is_empty(),
            "{} is missing required cases: {missing:?}",
            declaration.connector
        );
        for fixture in &fixtures {
            if let Err(report) = fixtures::run(connector.as_ref(), fixture) {
                panic!(
                    "{} case {}: {report}\n  the case is there for: {}",
                    declaration.connector, fixture.case, fixture.note
                );
            }
            checked += 1;
        }
    }
    assert!(checked > 0, "no connector was checked");
}

#[test]
fn every_declaration_holds_together() {
    for connector in connectors::all() {
        let declaration = connector.declaration();
        declaration
            .check()
            .unwrap_or_else(|e| panic!("{}: {e}", declaration.connector));
    }
}

/// A fixture that names a call the connector does not make, or misses one it does, fails.
/// Proved here so that the harness itself is not taken on trust.
#[test]
fn the_harness_notices_a_call_that_was_not_recorded() {
    let connector = connectors::find("mcp-gateway/1").expect("connector");
    let mut fixture = load("01-success.json");
    fixture.exchanges.clear();
    let report = fixtures::run(connector.as_ref(), &fixture).expect_err("should fail");
    assert!(report.contains("was not recorded"), "unexpected: {report}");
}

#[test]
fn the_harness_notices_a_changed_call() {
    let connector = connectors::find("mcp-gateway/1").expect("connector");
    let mut fixture = load("01-success.json");
    fixture.exchanges[0].expect.path = "/admin/v1/agents/somebody-else/registration".into();
    let report = fixtures::run(connector.as_ref(), &fixture).expect_err("should fail");
    assert!(
        report.contains("not the recorded one"),
        "unexpected: {report}"
    );
}

fn load(name: &str) -> Fixture {
    let path = directory_for("mcp-gateway/1").join(name);
    let text = std::fs::read_to_string(&path).expect("read fixture");
    Fixture::from_json(&text).expect("parse fixture")
}

/// A connector is `available` only once it has been run against a real account of that
/// kind. This list is the record of which ones have, and changing a line here is not the
/// test: the live test is. The MCP gateway is on it because the whole switch-off was run
/// through it end to end, with a real gateway refusing a real call afterwards.
const LIVE_TESTED: &[&str] = &[
    "mcp-gateway/1",
    "github/1",
    "okta/1",
    "slack/1",
    "aws-iam/1",
];

#[test]
fn only_a_live_tested_connector_says_it_is_available() {
    for connector in connectors::all() {
        let declaration = connector.declaration();
        let available = declaration.status == recorder_switch::connector::Status::Available;
        assert_eq!(
            available,
            LIVE_TESTED.contains(&declaration.connector.as_str()),
            "{} says {:?} and the live-tested list says otherwise. A connector becomes \
             available when its live test has passed against a real account of that \
             kind, and a passing mock is not that test",
            declaration.connector,
            declaration.status
        );
    }
}

/// Every action either names something that undoes it, or is one the target gets back by
/// authenticating again. Nothing in these estates leaves a person having to issue and
/// hand out a new credential, which is why none of them declares a null compensation.
#[test]
fn nothing_here_is_a_step_that_cannot_be_undone() {
    // Connector and action. Each one destroys nothing: the target gets its access back by
    // authenticating again once the freeze is lifted, so there is nothing to put back.
    let self_healing: &[(&str, &str)] = &[
        ("okta/1", "clear_user_sessions"),
        ("okta/1", "revoke_user_grants"),
        ("okta/1", "revoke_app_tokens"),
        ("entra/1", "revoke_user_sessions"),
        // The installation keeps its grants; an installation token is minted on demand
        // and the next mint hands out a fresh one.
        ("github/1", "revoke_installation_tokens"),
    ];
    // Actions the estate publishes no undo for. Each one is planned only where the tenant
    // has accepted it in writing, because the compiler leaves an uncompensated action out
    // of every plan otherwise. Slack is the whole list: it offers no call that puts a bot
    // user and its channel memberships back, so somebody installs the app again by hand.
    let needs_written_acceptance: &[(&str, &str)] = &[
        ("slack/1", "revoke_bot_token"),
        ("slack/1", "uninstall_app"),
        ("slack/1", "admin_uninstall_app"),
        ("slack/1", "reset_user_sessions"),
    ];
    let mut uncompensated = Vec::new();
    for connector in connectors::all() {
        let declaration = connector.declaration();
        // An action some other action names as its probe is a read. A read changes
        // nothing, so there is nothing to put back. GitHub declares its read as an action
        // of its own because the verify stage runs it through `execute`.
        let probes: Vec<&str> = declaration
            .actions
            .iter()
            .filter_map(|action| action.probe.as_deref())
            .collect();
        for action in &declaration.actions {
            if action.compensation.is_some() || probes.contains(&action.action.as_str()) {
                continue;
            }
            let known = (declaration.connector.as_str(), action.action.as_str());
            if !self_healing.contains(&known) && !needs_written_acceptance.contains(&known) {
                uncompensated.push(format!("\n  {} {}", declaration.connector, action.action));
            }
        }
    }
    assert!(
        uncompensated.is_empty(),
        "{} actions declare no compensation and are not on the list of steps that destroy \
         nothing and are not on the written-acceptance list. For each one, either name \
         the action that undoes it, or add it to one of those lists with a line saying \
         why:{}",
        uncompensated.len(),
        uncompensated.join("")
    );
}

/// The reach sentence is what a customer reads and what the receipt carries, so every one
/// of them names at least one thing the step does not reach, in those words. One rule,
/// mechanically checkable, and an editor can follow it without reading this test: write
/// "does not" or "cannot" in every reach sentence, about something real.
#[test]
fn every_reach_sentence_names_something_the_step_does_not_reach() {
    let mut missing = Vec::new();
    for connector in connectors::all() {
        let declaration = connector.declaration();
        for action in &declaration.actions {
            let reach = action.reach.to_ascii_lowercase();
            if !reach.contains("does not") && !reach.contains("cannot") {
                missing.push(format!(
                    "\n  {} {}: {}",
                    declaration.connector, action.action, action.reach
                ));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "{} reach sentences never say what the step does not reach. Add a clause \
         beginning \"It does not\" or \"It cannot\", about something real:{}",
        missing.len(),
        missing.join("")
    );
}

/// No connector may say a word that claims the world is now safe. The product's whole
/// position is that a step says what was done and never what is now true.
#[test]
fn no_declaration_claims_containment() {
    for connector in connectors::all() {
        let declaration = connector.declaration();
        let text = serde_json::to_string(&declaration).expect("a declaration serialises");
        let lowered = text.to_ascii_lowercase();
        for forbidden in [
            "contained",
            "secured",
            "fully revoked",
            "guarantee",
            "guaranteed",
            " safe",
        ] {
            assert!(
                !lowered.contains(forbidden),
                "{} uses the word {forbidden:?}",
                declaration.connector
            );
        }
    }
}

/// What the far end has to grant is part of the declaration, not a page somebody keeps in
/// step by hand. The console reads it from here, so these are the rules it can rely on.
#[test]
fn every_connectable_action_says_what_the_far_end_has_to_let_it_do() {
    for connector in connectors::all() {
        let declaration = connector.declaration();
        let available = declaration.status == recorder_switch::connector::Status::Available;
        for action in &declaration.actions {
            if available {
                assert!(
                    !action.needs.is_empty(),
                    "{} {} is connectable today and declares no permissions. The console can \
                     then only show a hand-written copy, which is the mirror that goes stale",
                    declaration.connector,
                    action.action
                );
            }
            for needed in &action.needs {
                assert!(
                    !needed.permission.trim().is_empty() && !needed.why.trim().is_empty(),
                    "{} {}: a permission carries the vendor's own string and a reason",
                    declaration.connector,
                    action.action
                );
            }
        }
    }
}

/// A live_run claim is a claim about a real account, so only a live-tested connector may
/// make one. Without this a coming_soon connector could say its permissions were proved.
#[test]
fn only_a_live_tested_connector_says_a_permission_came_from_a_real_run() {
    use recorder_switch::connector::Established;
    for connector in connectors::all() {
        let declaration = connector.declaration();
        let tested = LIVE_TESTED.contains(&declaration.connector.as_str());
        for action in &declaration.actions {
            for needed in &action.needs {
                if needed.established == Established::LiveRun {
                    assert!(
                        tested,
                        "{} {} says {} came from a real run, and no live test has passed \
                         for this connector",
                        declaration.connector, action.action, needed.permission
                    );
                }
            }
        }
    }
}

/// A customer reads the name, never the key. The console prints what the declaration says
/// rather than keeping its own map of pretty names, so the name has to be here and has to
/// be worth printing: an estate id repeated back is no better than the id alone.
#[test]
fn every_connector_says_what_it_is_called_to_somebody_outside() {
    for connector in connectors::all() {
        let declared = connector.declaration();
        let name = declared.display_name.trim();
        assert!(
            !name.is_empty(),
            "{}: declares no name a customer could read",
            declared.estate
        );
        assert_ne!(
            name, declared.estate,
            "{}: its name is its own key, which tells a customer nothing",
            declared.estate
        );
        assert!(
            !name.contains('-') || name.contains(' '),
            "{}: {name} reads like an identifier rather than a product's name",
            declared.estate
        );
        // A NAME IS NOT A CLAIM, and this is the field where one would arrive unnoticed,
        // because nothing downstream reads the prose. "Okta" names a product; "Okta (full
        // coverage)" would tell a customer something about our own reach that no live run
        // establishes. Raised by the hosted service thread, 31 December.
        for forbidden in ['(', ')', ':'] {
            assert!(
                !name.contains(forbidden),
                "{}: a name carries no {forbidden}, because what follows one is a claim",
                declared.estate
            );
        }
        assert!(
            name.chars().count() <= 40,
            "{}: {name} is long enough to be describing the connector rather than naming it",
            declared.estate
        );
    }
}
