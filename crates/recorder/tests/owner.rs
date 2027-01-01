//! Who is answerable for an agent: declared in the recorder's own setup, copied into the
//! receipt, and never borrowed from this machine when the traffic came from somebody
//! else's.
//!
//! The replay cases are the point of this file. A capture is traffic recorded elsewhere,
//! so an owner read from the configuration here would be a claim about another party's
//! agent, signed with this tenant's key. Absent is the honest answer, and these tests
//! fail if a later change makes it convenient to fill in.

use std::path::{Path, PathBuf};
use std::process::Command;

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-owner-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// An initialised folder, with `owner` added to it when one is given.
fn folder(name: &str, owner: Option<&str>) -> PathBuf {
    let dir = tempdir(name);
    let out = recorder()
        .args(["init", "--dir"])
        .arg(&dir)
        .args([
            "--tenant",
            "acme",
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
            "--for",
            "dana",
        ])
        .output()
        .expect("init runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if let Some(owner) = owner {
        let path = dir.join("recorder.toml");
        let text = std::fs::read_to_string(&path).expect("config reads");
        // Under [recorder], where the key lives. Inserting it before the next section
        // would land it in whichever section happens to follow.
        let line = text
            .lines()
            .find(|line| line.starts_with("estate = "))
            .expect("init writes an estate")
            .to_string();
        let text = text.replace(&line, &format!("{line}\nowner = \"{owner}\""));
        std::fs::write(&path, text).expect("config writes");
    }
    dir
}

/// The fixture as a capture, with the members named removed from its context.
fn capture(dir: &Path, without: &[&str], owner: Option<&str>) -> PathBuf {
    let fixture =
        std::fs::read_to_string("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
            .expect("fixture reads");
    let mut entry: serde_json::Value = serde_json::from_str(&fixture).expect("fixture parses");
    let context = entry["context"].as_object_mut().expect("a context");
    for name in without {
        context.remove(*name);
    }
    if let Some(owner) = owner {
        context.insert("owner".into(), serde_json::json!(owner));
    }
    let path = dir.join("capture.json");
    std::fs::write(&path, entry.to_string()).expect("capture writes");
    path
}

fn replay(dir: &Path, capture: &Path) -> String {
    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .arg(capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read_to_string(dir.join("receipts.jsonl")).expect("spool reads")
}

/// A tap over a command that exits at once, which still writes the configuration
/// receipt: the cheapest live receipt there is, and a live one is the point here.
fn tap(dir: &Path) -> String {
    let out = recorder()
        .arg("tap")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .args(["--quiet", "--"])
        .args(if cfg!(windows) {
            ["cmd", "/c", "exit"].as_slice()
        } else {
            ["true"].as_slice()
        })
        .stdin(std::process::Stdio::null())
        .output()
        .expect("tap runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read_to_string(dir.join("receipts.jsonl")).expect("spool reads")
}

#[test]
fn a_declared_owner_reaches_live_receipts_and_an_undeclared_one_is_absent() {
    let named = folder("named", Some("platform-team"));
    let written = tap(&named);
    assert!(
        written.contains("\"owner\":\"platform-team\""),
        "traffic this recorder was in the path of carries the owner: {written}"
    );

    let unnamed = folder("unnamed", None);
    let written = tap(&unnamed);
    assert!(
        !written.contains("\"owner\""),
        "no owner was declared, so the member is absent rather than empty: {written}"
    );
}

#[test]
fn a_replay_never_puts_this_machines_owner_on_somebody_elses_agent() {
    // The capture says nothing about an owner and this folder declares one. The receipt
    // must carry none: the traffic is not this machine's, so neither is the answer.
    let dir = folder("replay-borrows-nothing", Some("platform-team"));
    let written = replay(&dir, &capture(&dir, &["principal", "owner"], None));
    assert!(
        !written.contains("platform-team"),
        "a replayed receipt must not carry the local owner: {written}"
    );
    assert!(
        !written.contains("\"owner\""),
        "and the member is absent rather than blank: {written}"
    );
}

#[test]
fn a_capture_that_names_its_own_owner_keeps_it() {
    // The mirror of the rule above, and the reason it is a rule rather than a refusal:
    // where the capture itself recorded an owner, that is a fact about the traffic and
    // travels with it, exactly as its principal does.
    let dir = folder("capture-owner", Some("platform-team"));
    let written = replay(
        &dir,
        &capture(&dir, &["principal"], Some("another-company-ops")),
    );
    assert!(
        written.contains("\"owner\":\"another-company-ops\""),
        "the capture's own owner is what the receipt carries: {written}"
    );
    assert!(
        !written.contains("platform-team"),
        "and not this machine's: {written}"
    );
}

#[test]
fn read_says_what_a_declared_owner_is_worth() {
    // Read from a receipt that carries an owner at all. The recorder's own configuration
    // receipt is not an action and `read` gives it its own shape, so a tool call is the
    // receipt a customer meets this sentence on.
    let dir = folder("read", None);
    let capture = capture(&dir, &["principal"], Some("platform-team"));
    replay(&dir, &capture);
    let out = recorder()
        .arg("read")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .output()
        .expect("read runs");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("answerable for this agent"),
        "the owner is named in words: {said}"
    );
    // Short phrases only: the text is wrapped, so a longer one straddles a line break.
    assert!(said.contains("declared"), "and its limit is stated: {said}");
    assert!(
        said.contains("could have stopped it"),
        "including the part nobody should read past: {said}"
    );
}
