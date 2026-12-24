//! What the engine does with the customer's rules, stated as tests because every one of
//! these is a promise made in the specification.

use recorder_core::capture::{Deployment, Entry};
use recorder_policy::bundle::Bundle;
use recorder_policy::Engine;
use serde_json::json;

fn bundle_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/policy-bundle")
}

fn engine() -> Engine {
    Engine::new(Bundle::load(&bundle_dir()).expect("the example bundle loads"))
}

fn decide(entry_json: &str, estate: &str) -> recorder_core::record::Decision {
    let entry = Entry::parse(entry_json).expect("entry parses");
    let fallback = json!({ "type": "system" });
    let observed = entry
        .observe(&Deployment {
            principal: &fallback,
            estate,
            selectors: &[],
        })
        .expect("the adapter records it");
    engine().evaluate(&observed)
}

const WRITE_BY_THE_NAMED_AGENT: &str = r#"{
  "protocol": "mcp",
  "context": { "estate": "example-files", "client": { "name": "example-agent" },
               "principal": { "type": "system" } },
  "request": { "method": "tools/call", "params": { "name": "write_file",
               "arguments": { "path": "/srv/x" } } },
  "response": { "result": { "content": [] } }
}"#;

const DELETE_USER: &str = r#"{
  "protocol": "mcp",
  "context": { "estate": "example-files", "client": { "name": "example-agent" },
               "principal": { "type": "system" } },
  "request": { "method": "tools/call", "params": { "name": "delete_user",
               "arguments": { "user_id": "u_1" } } },
  "response": { "result": { "content": [] } }
}"#;

const PAYMENT_UNDER_A_HUMAN: &str = r#"{
  "protocol": "a2a",
  "context": { "revision": "1.0", "estate": "partner-agents",
               "caller": { "name": "invoice-agent" }, "callee": { "name": "payments-agent" },
               "principal": { "type": "human", "subject": "u_902", "idp": "okta" } },
  "request": { "method": "SendMessage", "params": { "message": { "role": "ROLE_AGENT",
               "parts": [{ "text": "pay" }], "metadata": { "skillId": "payment.send" } } } },
  "response": { "result": { "task": { "status": { "state": "TASK_STATE_COMPLETED" } } } }
}"#;

/// A tool nobody had thought of, in the production estate, called by something that is
/// not a person. The example's own estate rule names no tool and decides it anyway.
const A_NEW_TOOL_IN_PRODUCTION: &str = r#"{
  "protocol": "mcp",
  "context": { "estate": "production", "client": { "name": "example-agent" },
               "server": { "name": "payments-api", "version": "2.0" },
               "principal": { "type": "system" } },
  "request": { "method": "tools/call", "params": { "name": "ledger.entries.append",
               "arguments": { "amount": 1 } } },
  "response": { "result": { "content": [] } }
}"#;

#[test]
fn the_example_decides_by_the_estate_a_call_landed_in() {
    // The requirement names five kinds of thing a rule can see, and for a while the
    // example modelled three of them. These two rules are the other two: one about the
    // estate, one about the server, and neither names a tool, so both go on deciding for
    // tools that did not exist when they were written.
    let decision = decide(A_NEW_TOOL_IN_PRODUCTION, "production");
    assert_eq!(decision.decision, "deny");
    assert!(
        decision
            .matched
            .iter()
            .any(|rule| rule == "estates.production.read-only-for-agents"),
        "the estate rule decided it: {:?}",
        decision.matched
    );
    assert!(
        decision
            .matched
            .iter()
            .any(|rule| rule == "estates.the-payments-server-needs-a-named-human"),
        "and so did the rule about the server it landed on: {:?}",
        decision.matched
    );
}

#[test]
fn a_rule_that_permits_gives_allow_and_names_itself() {
    let decision = decide(WRITE_BY_THE_NAMED_AGENT, "example-files");
    assert_eq!(decision.decision, "allow");
    assert_eq!(
        decision.matched,
        vec!["tools.file-writes.by-the-reporting-agent"]
    );
    assert_eq!(decision.bundle_id, "example-bundle");
    assert!(decision.bundle_digest.starts_with("sha256:"));
    assert!(decision.engine.starts_with("cedar/"));
}

#[test]
fn a_rule_that_forbids_wins_over_one_that_permits() {
    let decision = decide(DELETE_USER, "example-files");
    assert_eq!(decision.decision, "deny");
    assert_eq!(
        decision.matched,
        vec!["tools.user-deletion.never-from-an-agent"]
    );
}

#[test]
fn an_action_no_rule_matched_takes_the_bundles_own_default() {
    let mut entry: serde_json::Value =
        serde_json::from_str(WRITE_BY_THE_NAMED_AGENT).expect("json");
    entry["context"]["client"]["name"] = json!("some-other-agent");
    let decision = decide(&entry.to_string(), "example-files");
    assert_eq!(decision.decision, "deny");
    assert_eq!(decision.reason.as_deref(), Some("no_matching_policy"));
    assert!(decision.matched.is_empty());
}

#[test]
fn obligations_are_recorded_and_not_performed() {
    let decision = decide(PAYMENT_UNDER_A_HUMAN, "partner-agents");
    assert_eq!(decision.decision, "allow_with_obligations");
    assert_eq!(
        decision.obligations,
        vec!["notify_finance_channel", "retain_7y"]
    );
}

#[test]
fn the_same_action_decided_twice_gives_the_same_answer() {
    let first = decide(PAYMENT_UNDER_A_HUMAN, "partner-agents");
    let second = decide(PAYMENT_UNDER_A_HUMAN, "partner-agents");
    assert_eq!(first.decision, second.decision);
    assert_eq!(first.matched, second.matched);
    assert_eq!(first.bundle_digest, second.bundle_digest);
}

#[test]
fn the_digest_covers_the_rules_and_changes_when_they_do() {
    let dir = tempdir("digest");
    copy_bundle(&dir);
    let before = Bundle::load(&dir).expect("loads").digest;

    let policy = dir.join("policies/00-tools.cedar");
    let text = std::fs::read_to_string(&policy).expect("readable");
    std::fs::write(&policy, text.replace("write_file", "write_file_v2")).expect("writable");
    let after = Bundle::load(&dir).expect("loads").digest;

    assert_ne!(before, after, "a rule changed and the digest did not");
}

/// The point of modelling the estate and the server as entities rather than as two more
/// strings: a rule about an estate covers a tool nobody had added when it was written.
#[test]
fn a_rule_about_an_estate_covers_a_tool_it_never_names() {
    let dir = tempdir("hierarchy");
    copy_bundle(&dir);
    let policy = dir.join("policies/90-estate.cedar");
    std::fs::write(
        &policy,
        "@id(\"estate.nothing-in-this-one\")\n\
         forbid (principal, action == Action::\"call\", resource)\n\
         when { resource in Estate::\"example-files\" };\n",
    )
    .expect("writable");
    let manifest = dir.join("bundle.json");
    let text = std::fs::read_to_string(&manifest).expect("readable");
    std::fs::write(
        &manifest,
        text.replace(
            "\"policies/00-tools.cedar\"",
            "\"policies/00-tools.cedar\",\n    \"policies/90-estate.cedar\"",
        ),
    )
    .expect("writable");

    let engine = recorder_policy::Engine::new(Bundle::load(&dir).expect("the bundle loads"));
    let entry = Entry::parse(WRITE_BY_THE_NAMED_AGENT).expect("entry parses");
    let fallback = json!({ "type": "system" });
    let observed = entry
        .observe(&Deployment {
            principal: &fallback,
            estate: "example-files",
            selectors: &[],
        })
        .expect("the adapter records it");
    let decision = engine.evaluate(&observed);

    assert_eq!(decision.decision, "deny");
    assert!(
        decision
            .matched
            .contains(&"estate.nothing-in-this-one".to_string()),
        "the estate rule is the one that matched: {:?}",
        decision.matched
    );
}

#[test]
fn a_bundle_that_states_no_default_is_refused() {
    let dir = tempdir("no-default");
    copy_bundle(&dir);
    let manifest = dir.join("bundle.json");
    let text = std::fs::read_to_string(&manifest).expect("readable");
    std::fs::write(&manifest, text.replace("\"default\": \"deny\",", "")).expect("writable");

    let error = match Bundle::load(&dir) {
        Err(error) => error,
        Ok(_) => panic!("a bundle with no default must be refused"),
    };
    assert!(error.contains("deny:"), "{error}");
    assert!(error.contains("not_evaluated:"), "{error}");
}

#[test]
fn a_bundle_whose_default_is_not_evaluated_never_produces_a_deny_it_was_not_asked_for() {
    let dir = tempdir("undecided");
    copy_bundle(&dir);
    let manifest = dir.join("bundle.json");
    let text = std::fs::read_to_string(&manifest).expect("readable");
    std::fs::write(
        &manifest,
        text.replace("\"default\": \"deny\"", "\"default\": \"not_evaluated\""),
    )
    .expect("writable");

    let engine = Engine::new(Bundle::load(&dir).expect("loads"));
    let mut entry: serde_json::Value =
        serde_json::from_str(WRITE_BY_THE_NAMED_AGENT).expect("json");
    entry["context"]["client"]["name"] = json!("some-other-agent");
    let parsed = Entry::parse(&entry.to_string()).expect("entry");
    let fallback = json!({ "type": "system" });
    let observed = parsed
        .observe(&Deployment {
            principal: &fallback,
            estate: "example-files",
            selectors: &[],
        })
        .expect("recorded");

    let decision = engine.evaluate(&observed);
    assert_eq!(decision.decision, "not_evaluated");
    assert_eq!(decision.reason.as_deref(), Some("no_matching_policy"));
}

fn tempdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-bundle-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("policies")).expect("temp dir");
    dir
}

fn copy_bundle(into: &std::path::Path) {
    let from = bundle_dir();
    for name in [
        "bundle.json",
        "schema.cedarschema",
        "policies/00-tools.cedar",
        "policies/10-payments.cedar",
        "policies/20-estates.cedar",
    ] {
        std::fs::copy(from.join(name), into.join(name)).expect("copy");
    }
}

mod signature {
    use super::{copy_bundle, tempdir};
    use recorder_policy::bundle::Bundle;
    use recorder_policy::signature;

    fn key(dir: &std::path::Path, name: &str) -> recorder_core::sign::Key {
        let (private, public) = recorder_core::sign::keygen().expect("a key pair");
        let path = dir.join(format!("{name}.private"));
        recorder_core::sign::write_secret(&path, &private).expect("writable");
        std::fs::write(
            dir.join(format!("{name}.public.json")),
            serde_json::to_string(&public).expect("a jwk"),
        )
        .expect("writable");
        recorder_core::sign::Key::load(&path, name).expect("the key loads")
    }

    fn public(dir: &std::path::Path, name: &str) -> serde_json::Value {
        let text = std::fs::read_to_string(dir.join(format!("{name}.public.json")))
            .expect("the public half");
        serde_json::from_str(&text).expect("a jwk")
    }

    #[test]
    fn a_signed_bundle_checks_out_and_an_edited_one_does_not() {
        let dir = tempdir("signed");
        copy_bundle(&dir);
        let signing = key(&dir, "owner");

        let bundle = Bundle::load(&dir).expect("loads");
        signature::write(&dir, &bundle, &signing).expect("signed");
        let bundle = Bundle::load(&dir).expect("loads again");
        assert_eq!(
            signature::check(&dir, &bundle, &public(&dir, "owner")).expect("checks out"),
            "owner"
        );

        // One character of one rule, which is all it takes.
        let policy = dir.join("policies/00-tools.cedar");
        let text = std::fs::read_to_string(&policy).expect("readable");
        std::fs::write(&policy, text.replace("write_file", "write_anything")).expect("writable");
        let changed = Bundle::load(&dir).expect("still loads");
        let error = signature::check(&dir, &changed, &public(&dir, "owner"))
            .expect_err("a changed bundle must not pass");
        assert!(
            error.contains("changed since they were signed"),
            "it says what happened: {error}"
        );
    }

    #[test]
    fn a_signature_by_another_key_is_not_this_owners_signature() {
        let dir = tempdir("other-key");
        copy_bundle(&dir);
        let theirs = key(&dir, "somebody-else");
        key(&dir, "owner");

        let bundle = Bundle::load(&dir).expect("loads");
        signature::write(&dir, &bundle, &theirs).expect("signed");
        let bundle = Bundle::load(&dir).expect("loads again");
        let error = signature::check(&dir, &bundle, &public(&dir, "owner"))
            .expect_err("another key's signature must not pass");
        assert!(
            error.contains("does not check out"),
            "it says the signature failed: {error}"
        );
    }

    #[test]
    fn a_bundle_with_no_signature_beside_it_says_how_to_make_one() {
        let dir = tempdir("unsigned");
        copy_bundle(&dir);
        key(&dir, "owner");
        let bundle = Bundle::load(&dir).expect("loads");
        let error = signature::check(&dir, &bundle, &public(&dir, "owner"))
            .expect_err("an unsigned bundle must not pass");
        assert!(error.contains("--sign-with"), "{error}");
    }
}
