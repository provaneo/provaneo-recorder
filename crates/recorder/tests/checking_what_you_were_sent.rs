//! Checking a receipt somebody sent you, which is the ordinary case for a reader: they
//! hold one file and nothing else. Every fault here was found by running the published
//! 0.1.11 binary against the worked example, and each one turned a check somebody was
//! invited to make into an argument with the tool.

use std::path::Path;
use std::process::Command;

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn tempdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-sent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// A folder with one real receipt in its spool, written by the binary under test.
fn recorded(dir: &Path) {
    let out = recorder()
        .args(["init", "--dir"])
        .arg(dir)
        .args([
            "--tenant",
            "acme",
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
        ])
        .output()
        .expect("init runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .arg("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The newest receipt of that spool, on its own, as somebody would be sent it.
fn one_receipt(dir: &Path) -> std::path::PathBuf {
    let spool = std::fs::read_to_string(dir.join("receipts.jsonl")).expect("spool reads");
    let last = spool
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .expect("a receipt");
    let path = dir.join("sent.json");
    std::fs::write(&path, last).expect("receipt writes");
    path
}

#[test]
fn a_receipt_on_its_own_is_checked_without_a_configuration_or_a_spool() {
    let dir = tempdir("alone");
    recorded(&dir);
    let receipt = one_receipt(&dir);

    // Nothing of the recorder's travels with the receipt except the published trust root,
    // and the folder this runs in holds no configuration at all.
    let away = tempdir("alone-away");
    std::fs::copy(&receipt, away.join("sent.json")).expect("receipt copies");
    std::fs::copy(dir.join("trust-root.json"), away.join("trust-root.json")).expect("root copies");

    let out = recorder()
        .current_dir(&away)
        .args(["verify", "sent.json", "--trust-root", "trust-root.json"])
        .output()
        .expect("verify runs");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "a receipt sent on its own is checkable: {}{said}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        said.contains("signature    valid"),
        "the signature is checked: {said}"
    );
    // The chain says nothing here and must not pretend otherwise, because the run it came
    // from was not supplied.
    assert!(
        said.contains("chain        not checked"),
        "the chain is honest: {said}"
    );
}

#[test]
fn without_a_configuration_the_refusal_names_the_way_through() {
    let dir = tempdir("nameless");
    recorded(&dir);
    let receipt = one_receipt(&dir);
    let away = tempdir("nameless-away");
    std::fs::copy(&receipt, away.join("sent.json")).expect("receipt copies");

    let out = recorder()
        .current_dir(&away)
        .args(["verify", "sent.json"])
        .output()
        .expect("verify runs");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "it cannot check a signature with no trust root"
    );
    assert!(
        said.contains("--trust-root"),
        "it names the flag that gets the reader through: {said}"
    );
}

#[test]
fn every_option_the_output_asks_for_exists() {
    // The checks come from the published reader, which names three flags in its own notes:
    // --trust-root when there is no trust root, --chain for a lone receipt, --checkpoint
    // for an anchor with no proof. The published 0.1.11 printed all three and accepted
    // none of them, so a reader following its advice met "unexpected argument".
    for flag in ["--trust-root", "--chain", "--checkpoint"] {
        for command in ["verify", "read"] {
            let out = recorder()
                .args([command, flag, "no-such-file"])
                .output()
                .expect("the command runs");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(
                !said.contains("unexpected argument"),
                "{command} refuses {flag}, which its own output tells a reader to pass: {said}"
            );
        }
    }
}

#[test]
fn checking_needs_no_signing_key_and_recording_says_so_by_name() {
    let dir = tempdir("keyless");
    recorded(&dir);

    // The configuration a person is handed for checking should not have to name a private
    // file they will never hold.
    let config = std::fs::read_to_string(dir.join("recorder.toml")).expect("config reads");
    let keyless: String = config
        .lines()
        .filter(|line| !line.trim_start().starts_with("private_key"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(dir.join("recorder.toml"), keyless).expect("config writes");

    let out = recorder()
        .arg("verify")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .output()
        .expect("verify runs");
    assert!(
        out.status.success(),
        "checking needs no key: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Recording does need one, and says which field is missing rather than failing on a
    // path the person never wrote.
    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .arg("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
        .output()
        .expect("replay runs");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "it cannot write receipts with no key"
    );
    assert!(said.contains("private_key"), "it names the field: {said}");
    assert!(said.contains("acme/"), "it names the key it wanted: {said}");
}
