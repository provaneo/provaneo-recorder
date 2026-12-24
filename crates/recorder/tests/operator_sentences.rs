//! One test for each sentence the operator reads while choosing a setting, exercising the
//! setting itself.
//!
//! Every fault these defend had the same shape: the program told the operator what a
//! setting would do, and did something else. A wrong behaviour is found by somebody
//! eventually; a wrong sentence beside a right behaviour is believed for years.

use std::path::Path;
use std::process::Command;

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn tempdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "provaneo-sentences-{name}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn init(dir: &Path, extra: &[&str]) -> std::process::Output {
    let mut command = recorder();
    command
        .arg("init")
        .arg("--dir")
        .arg(dir)
        .arg("--tenant")
        .arg("acme")
        .arg("--for")
        .arg("dev-01");
    command.args(extra);
    command.output().expect("init runs")
}

/// "fail_closed: policy that cannot be evaluated stops the action." Nothing is stopped
/// outside enforced mode, so the pair is refused rather than printed as a guarantee.
#[test]
fn fail_closed_is_refused_wherever_nothing_would_be_refused() {
    let dir = tempdir("closed");
    let out = init(
        &dir,
        &[
            "--shape",
            "gateway",
            "--fail-mode",
            "closed",
            "--when-full",
            "keep-oldest",
        ],
    );
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "a gateway with no bundle refuses nothing, so this must not be written: {said}"
    );
    assert!(
        said.contains("policy bundle"),
        "it names what fail_closed needs: {said}"
    );
    assert!(
        !dir.join("recorder.toml").exists(),
        "nothing is written when it refuses"
    );

    // And the configuration refuses the same pair however the file came to say it.
    let dir = tempdir("closed-by-hand");
    let ok = init(
        &dir,
        &[
            "--shape",
            "gateway",
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
        ],
    );
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let config = dir.join("recorder.toml");
    let text = std::fs::read_to_string(&config).expect("the configuration");
    std::fs::write(&config, text.replace("fail_open", "fail_closed")).expect("rewritten");

    let out = recorder()
        .args(["validate", "--config"])
        .arg(&config)
        .output()
        .expect("validate runs");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it must not load: {said}");
    assert!(said.contains("observed"), "it names the mode: {said}");
}

/// `verify` printed "the signature cannot be checked" and exited 0, so a person read that
/// nothing was checked while a script was told the receipt had passed.
#[test]
fn a_receipt_cannot_pass_when_there_was_nothing_to_check_the_signature_against() {
    let dir = tempdir("no-root");
    let out = init(&dir, &["--fail-mode", "open", "--when-full", "keep-oldest"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // One captured exchange, in the shape `replay` reads.
    let session = dir.join("session.jsonl");
    let one = std::fs::read_to_string("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
        .expect("the fixture is readable");
    let one: serde_json::Value = serde_json::from_str(&one).expect("one entry");
    std::fs::write(
        &session,
        format!("{}\n", serde_json::to_string(&one).expect("an entry")),
    )
    .expect("a session");

    let replayed = recorder()
        .args(["replay", "--config"])
        .arg(dir.join("recorder.toml"))
        .arg(&session)
        .output()
        .expect("replay runs");
    assert!(
        replayed.status.success(),
        "{}",
        String::from_utf8_lossy(&replayed.stderr)
    );

    std::fs::remove_file(dir.join("trust-root.json")).expect("the trust root goes missing");
    for command in ["verify", "read"] {
        let out = recorder()
            .args([command, "--config"])
            .arg(dir.join("recorder.toml"))
            .output()
            .expect("it runs");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "`{command}` must not exit 0 with nothing checked: {said}"
        );
        assert!(
            said.contains("trust-root.json"),
            "`{command}` says where the file belongs: {said}"
        );
    }
}

/// `validate` said a configuration was valid and the recorder then refused to start with
/// it, which is the one thing that command exists not to do.
#[test]
fn validate_refuses_what_a_start_would_refuse() {
    let dir = tempdir("validate");
    let out = init(&dir, &["--fail-mode", "open", "--when-full", "keep-oldest"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let config = dir.join("recorder.toml");

    let valid = |what: &str| {
        let out = recorder()
            .args(["validate", "--config"])
            .arg(&config)
            .output()
            .expect("validate runs");
        assert!(
            !out.status.success(),
            "validate passed a configuration a start refuses: {what}\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };

    // A facet declared over a key file that is not there.
    let text = std::fs::read_to_string(&config).expect("the configuration");
    std::fs::write(
        &config,
        format!(
            "{text}\n[[selector]]\nname = \"file\"\nfrom = \"path\"\ntransform = \"hash\"\nkey_file = \"{}\"\n",
            dir.join("absent.key").display().to_string().replace('\\', "\\\\")
        ),
    )
    .expect("writable");
    valid("a selector key file that does not exist");

    // The trust root, without which nothing can check the receipts this writes.
    std::fs::write(&config, &text).expect("writable");
    std::fs::rename(dir.join("trust-root.json"), dir.join("moved.json")).expect("moved");
    valid("a missing trust root");
    std::fs::rename(dir.join("moved.json"), dir.join("trust-root.json")).expect("moved back");

    // And the configuration it started from is still valid, so these are the settings
    // being refused rather than the command refusing everything.
    let out = recorder()
        .args(["validate", "--config"])
        .arg(&config)
        .output()
        .expect("validate runs");
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
