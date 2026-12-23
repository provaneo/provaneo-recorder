//! The path a newcomer takes, start to finish: set a folder up, record a session, check
//! what was written. If this test needs changing, the README needs changing with it.

use std::path::Path;
use std::process::Command;

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn init(dir: &Path, extra: &[&str]) -> std::process::Output {
    let mut command = recorder();
    command
        .arg("init")
        .arg("--dir")
        .arg(dir)
        .arg("--tenant")
        .arg("acme");
    command.args(extra);
    command.output().expect("init runs")
}

#[test]
fn init_refuses_to_choose_the_two_choices_for_you() {
    let dir = tempdir("refuses");
    let out = init(&dir, &[]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success(),
        "init must refuse without both choices"
    );
    assert!(
        said.contains("--fail-mode open"),
        "it names the fail mode choice: {said}"
    );
    assert!(
        said.contains("--when-full keep-oldest"),
        "it names the overflow choice: {said}"
    );
    assert!(
        !dir.join("recorder.toml").exists(),
        "nothing is written when it refuses"
    );

    // One of the two is not enough either.
    let out = init(&dir, &["--fail-mode", "open"]);
    assert!(!out.status.success(), "one choice is not both");
}

#[test]
fn who_the_agent_acts_for_is_declared_or_honestly_absent() {
    // The promise on the front of this product is a record that names a person, so a
    // folder set up without naming one has to say nobody was named rather than imply one.
    let dir = tempdir("principal");
    let out = init(&dir, &["--fail-mode", "open", "--when-full", "keep-oldest"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let config = std::fs::read_to_string(dir.join("recorder.toml")).expect("config reads");
    assert!(config.contains("type = \"system\""), "{config}");
    assert!(
        !config.contains("subject"),
        "nobody is named when nobody was given: {config}"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("nobody was named"),
        "init says so in plain words"
    );

    // A name that cannot be recorded as it stands is refused outright, and nothing is left
    // behind, because the value is written verbatim into every receipt.
    let awkward = tempdir("principal-awkward");
    std::fs::remove_dir_all(&awkward).expect("start from nothing");
    let out = init(
        &awkward,
        &[
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
            "--for",
            "da\"na",
        ],
    );
    assert!(!out.status.success(), "a quoted name must be refused");
    assert!(
        !awkward.exists(),
        "a refusal leaves no half-made folder behind"
    );

    let named = tempdir("principal-named");
    let out = init(
        &named,
        &[
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
            "--for",
            "dana",
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let config = std::fs::read_to_string(named.join("recorder.toml")).expect("config reads");
    assert!(config.contains("type = \"human\""), "{config}");
    assert!(config.contains("subject = \"dana\""), "{config}");

    // And the name has to reach the receipt, not just the file. The fixture is stripped of
    // its own principal first, because a capture that states who was acting keeps that
    // name: it records what was true where it was taken, not here.
    let capture = named.join("capture.json");
    let fixture =
        std::fs::read_to_string("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
            .expect("fixture reads");
    let mut entry: serde_json::Value = serde_json::from_str(&fixture).expect("fixture parses");
    entry["context"]
        .as_object_mut()
        .expect("a context")
        .remove("principal");
    std::fs::write(&capture, entry.to_string()).expect("capture writes");

    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(named.join("recorder.toml"))
        .arg(&capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written = std::fs::read_to_string(named.join("receipts.jsonl")).expect("spool reads");
    assert!(
        written.contains("\"principal\":{\"type\":\"human\",\"subject\":\"dana\"}"),
        "the receipt names who was declared: {written}"
    );
}

#[test]
fn a_recorded_session_checks_out_and_an_edited_one_does_not() {
    let dir = tempdir("session");
    let out = init(&dir, &["--fail-mode", "open", "--when-full", "keep-oldest"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for name in ["recorder.toml", "trust-root.json", "keys/tenant.private"] {
        assert!(dir.join(name).exists(), "init writes {name}");
    }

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

    let checked = recorder()
        .arg("verify")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .output()
        .expect("verify runs");
    let report = String::from_utf8_lossy(&checked.stdout);
    assert!(
        checked.status.success(),
        "a receipt we just wrote must pass: {report}"
    );
    assert!(report.contains("signature    valid"), "{report}");
    // One receipt has nothing either side of it, so the chain line says so rather than
    // claiming more than it checked.
    assert!(report.contains("chain        not checked"), "{report}");

    // Change one recorded value. The digest no longer matches what was signed.
    let spool = dir.join("receipts.jsonl");
    let text = std::fs::read_to_string(&spool).expect("spool reads");
    assert!(
        !text.contains("\"quarterly"),
        "no argument value is ever recorded"
    );
    std::fs::write(&spool, text.replace("mcp/", "mcq/")).expect("spool writes");

    let checked = recorder()
        .arg("verify")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .output()
        .expect("verify runs");
    let report = String::from_utf8_lossy(&checked.stdout);
    assert_eq!(
        checked.status.code(),
        Some(1),
        "an edited receipt exits 1: {report}"
    );
    assert!(report.contains("signature    invalid"), "{report}");
}

fn tempdir(name: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("provaneo-first-run-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}
