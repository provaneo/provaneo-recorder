//! The plain-words view has one job: a person who is not an engineer reads it and is not
//! misled. These assertions are the places where it could mislead them.

use std::path::Path;
use std::process::Command;

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn read(dir: &Path) -> std::process::Output {
    recorder()
        .arg("read")
        .arg("--config")
        .arg(dir.join("recorder.toml"))
        .output()
        .expect("read runs")
}

fn session(name: &str, capture: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-plain-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = recorder()
        .args(["init", "--fail-mode", "open", "--when-full", "keep-oldest"])
        .args(["--for", "dana", "--dir"])
        .arg(&dir)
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
        .arg(capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    dir
}

#[test]
fn a_receipt_reads_as_sentences_and_says_what_it_cannot_tell_you() {
    let dir = session(
        "sentences",
        "../recorder-core/fixtures/mcp/01-tool-call-succeeded.json",
    );
    let out = read(&dir);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "a sound receipt reads cleanly: {said}"
    );

    // The six things the view exists to say.
    assert!(said.contains("asked"), "who asked whom: {said}");
    assert!(
        said.contains("No person is named"),
        "a capture that names nobody must not borrow the name from the config: {said}"
    );
    assert!(
        said.contains("No rules were set up"),
        "a decision that was never made must not read as an approval: {said}"
    );
    assert!(
        said.contains("the recorder puts no value in a receipt on its own"),
        "what the receipt cannot tell you: {said}"
    );
    assert!(
        said.contains("Nothing in this receipt has been changed"),
        "the verdict in plain words: {said}"
    );

    // An argument value must no more appear here than in the receipt itself.
    assert!(
        !said.contains("quarterly"),
        "no argument value is printed: {said}"
    );

    // Every code it quotes is under a heading that says they are codes, and the hash is
    // printed whole, because an abbreviated digest cannot be checked.
    assert!(said.contains("The codes behind each"), "{said}");
    assert!(said.contains("sha256:"), "{said}");
    assert!(
        !said.contains("..."),
        "a digest is never abbreviated: {said}"
    );
}

#[test]
fn an_edited_receipt_warns_before_it_describes_anything() {
    let dir = session(
        "edited",
        "../recorder-core/fixtures/mcp/01-tool-call-succeeded.json",
    );
    let spool = dir.join("receipts.jsonl");
    let text = std::fs::read_to_string(&spool).expect("spool reads");
    std::fs::write(&spool, text.replace("mcp/", "mcq/")).expect("spool writes");

    let out = read(&dir);
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(1),
        "an edited receipt exits 1: {said}"
    );
    assert!(
        said.starts_with("DO NOT TRUST WHAT FOLLOWS."),
        "the warning comes before the description, not after it: {said}"
    );
    assert!(said.contains("What failed: signature"), "{said}");
}

#[test]
fn a_declared_name_is_printed_and_said_to_be_unchecked() {
    let dir = session(
        "named",
        "../recorder-core/fixtures/mcp/05-unidentified-client-and-unknown-revision.json",
    );
    let printed = read(&dir);
    let said = String::from_utf8_lossy(&printed.stdout);
    assert!(said.contains(", a person"), "the name is printed: {said}");
    assert!(
        said.contains("That name was declared"),
        "a declared name must never read as a verified one: {said}"
    );
}

#[test]
fn the_setup_note_is_not_read_as_an_action() {
    // Only a tap writes the configuration note, and it writes it before any traffic, so a
    // tap over a command that does nothing leaves exactly that one receipt. The command
    // differs by platform because this test must run wherever the recorder is built.
    let dir = std::env::temp_dir().join(format!("provaneo-plain-setup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let out = recorder()
        .args(["init", "--fail-mode", "open", "--when-full", "keep-oldest"])
        .args(["--for", "dana", "--dir"])
        .arg(&dir)
        .output()
        .expect("init runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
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

    let printed = read(&dir);
    let said = String::from_utf8_lossy(&printed.stdout);
    assert!(
        said.contains("This is not an action."),
        "the recorder's own note must not read as an agent calling a tool: {said}"
    );
    assert!(
        said.contains("It was running as a tap"),
        "the shape in force decides what the other receipts mean: {said}"
    );
    assert!(
        said.contains("Rules were in observed mode"),
        "observed mode must be stated where it was chosen: {said}"
    );
}

/// A receipt that carries a declared facet must not be described with the sentence used
/// for one that carries none. `prefix` keeps the first characters of a value literally, so
/// output claiming the values are never in a receipt would be denying, in sentences meant
/// for somebody who cannot read the JSON, the one disclosure the receipt really holds.
#[test]
fn a_declared_facet_is_named_as_the_exception_rather_than_denied() {
    let dir = session(
        "facets",
        "../recorder-core/fixtures/mcp/01-tool-call-succeeded.json",
    );
    let config = dir.join("recorder.toml");
    let mut text = std::fs::read_to_string(&config).expect("the configuration");
    text.push_str(
        "\n[[selector]]\nname = \"folder\"\nfrom = \"path\"\ntransform = \"prefix\"\nlength = 6\n",
    );
    std::fs::write(&config, text).expect("the configuration is written");

    // Record again, so a receipt in the run carries the facet.
    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(&config)
        .arg("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let said = String::from_utf8_lossy(&read(&dir).stdout).to_string();
    assert!(
        said.contains("also asked it to record"),
        "the facet itself is described: {said}"
    );
    assert!(
        said.contains("apart from the facts"),
        "the paragraph above names the exception: {said}"
    );
    assert!(
        !said.contains("cannot tell you which file"),
        "a receipt holding part of the path must not say it cannot tell you which file: \
         {said}"
    );
    assert!(
        !said.contains("never the values"),
        "no absolute claim about values survives anywhere in the output: {said}"
    );
}
