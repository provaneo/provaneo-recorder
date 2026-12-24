//! The promise that argument values never leave the machine, asserted rather than
//! described.
//!
//! Every other check in this repository asks whether a receipt is sound. This one asks
//! whether anything the recorder sends anywhere can carry what was in a call's arguments.
//! The difference matters: a receipt with no argument values in it says nothing about the
//! shipper, the witness or the recorder's own output, and those are the paths by which
//! argument content would actually reach somebody else.
//!
//! The method is a canary. A capture is recorded whose argument values are strings that
//! appear nowhere else in this repository, and then every outbound path is driven for real
//! and searched for them: the spool on disk, the bytes a collector receives, what the
//! witness is offered, and everything the commands print. A test that only proves the
//! absence of something would pass if nothing had happened at all, so each path also
//! asserts that it carried the receipt it was supposed to carry.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Values that exist nowhere else in this repository, so a match is this call's arguments
/// and not a coincidence. Searched for as bytes, so an escaped or re-encoded copy is still
/// found.
const CANARY_VALUE: &str = "CANARY-7f3a1d-argument-value";
const CANARY_PATH: &str = "/CANARY-7f3a1d/secret-report.csv";

fn recorder() -> Command {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
}

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-canary-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// The capture the fixtures provide, with its argument values replaced by the canary. The
/// tool name, the argument names and the schema are left alone: those are recorded on
/// purpose, and a test that forbade them would be testing the wrong promise.
fn capture_with_canary(dir: &Path) -> PathBuf {
    let source = Path::new("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json");
    let text = std::fs::read_to_string(source).expect("fixture reads");
    let text = text
        .replace("revenue,41200\\n", CANARY_VALUE)
        .replace("/srv/reports/q4.csv", CANARY_PATH);
    assert!(
        text.contains(CANARY_VALUE) && text.contains(CANARY_PATH),
        "the canary has to be in the capture, or this test proves nothing"
    );
    let path = dir.join("capture-with-canary.json");
    std::fs::write(&path, text).expect("capture writes");
    path
}

fn free(bytes: &[u8], what: &str) {
    for canary in [CANARY_VALUE, CANARY_PATH] {
        assert!(
            !bytes
                .windows(canary.len())
                .any(|window| window == canary.as_bytes()),
            "{what} carries an argument value"
        );
    }
}

fn init(dir: &Path) {
    let out = recorder()
        .args(["init", "--tenant", "canary"])
        .arg("--dir")
        .arg(dir)
        .args([
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
            "--for",
            "canary-test",
        ])
        .output()
        .expect("init runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn no_path_out_of_this_machine_carries_an_argument_value() {
    let dir = tempdir("outbound");
    init(&dir);
    let config = dir.join("recorder.toml");
    let capture = capture_with_canary(&dir);

    // The recording itself, and what it printed while doing it.
    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(&config)
        .arg(&capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    free(&out.stdout, "replay's own output");
    free(&out.stderr, "replay's own diagnostics");

    // The spool, which is the file a receipt lives in and the file somebody copies.
    let spool = dir.join("receipts.jsonl");
    let written = std::fs::read(&spool).expect("spool reads");
    free(&written, "the spool");
    let text = String::from_utf8_lossy(&written);
    assert!(
        text.contains("write_file") && text.contains("params_hash"),
        "the receipt has to be there, or the absence above means nothing"
    );
    assert!(
        text.contains("\"contents\"") && text.contains("\"path\""),
        "argument NAMES are recorded on purpose, and this test must not pass by \
         recording nothing at all"
    );

    // Everything the reader prints, in both of its forms. `verify` prints the checker's
    // layout and `read` prints sentences, so each is asserted against what it really
    // prints: a test that demanded the same words of both would pass by printing nothing.
    for (command, must_contain) in [("verify", "signature"), ("read", "write_file")] {
        let out = recorder()
            .arg(command)
            .arg("--config")
            .arg(&config)
            .output()
            .expect("reader runs");
        free(&out.stdout, command);
        free(&out.stderr, command);
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(must_contain),
            "{command} has to have described the receipt, or its silence proves nothing"
        );
    }

    // What a witness would be offered. Anchoring sends a root and a range and nothing
    // else, and --dry-run prints exactly what would be sent.
    let mut toml = std::fs::read_to_string(&config).expect("config reads");
    toml.push_str(
        "\n[anchor]\nwitness = \"https://witness.invalid\"\nlog = \"canary\"\n\
         token_file = \"keys/witness.token\"\nmin_receipts = 1\n",
    );
    std::fs::write(&config, &toml).expect("config writes");
    std::fs::write(dir.join("keys/witness.token"), "not-a-real-token\n").expect("token writes");
    let out = recorder()
        .arg("anchor")
        .arg("--config")
        .arg(&config)
        .arg("--dry-run")
        .output()
        .expect("anchor runs");
    free(&out.stdout, "what the witness is offered");
    free(&out.stderr, "anchor's diagnostics");
    // The dry run reports on standard error, the stream the recorder talks on, because
    // standard output belongs to the traffic it is forwarding.
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && said.contains("\"root\""),
        "the dry run has to print the batch it would send: {said}"
    );
}

/// The collector path, driven against a real listener so that the bytes asserted on are
/// the bytes a collector would receive, not a guess about them.
#[test]
fn what_a_collector_receives_carries_no_argument_value() {
    let node = matches!(
        Command::new("node").arg("--version").output(),
        Ok(out) if out.status.success()
    );
    if !node {
        eprintln!("no node on this machine, so the collector path is not exercised here");
        return;
    }

    let dir = tempdir("collector");
    init(&dir);
    let config = dir.join("recorder.toml");
    let capture = capture_with_canary(&dir);
    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(&config)
        .arg(&capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // A port nobody else is using, derived from this process so parallel runs do not
    // collide.
    let port = 21000 + (std::process::id() % 4000) as u16;
    let ledger = dir.join("ledger.jsonl");
    let mut stub = Command::new("node")
        .arg("../../examples/ingest-stub.mjs")
        .arg(port.to_string())
        .arg(&ledger)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("ingest stub starts");
    std::thread::sleep(std::time::Duration::from_millis(700));

    let mut toml = std::fs::read_to_string(&config).expect("config reads");
    toml.push_str(&format!(
        "\n[ship]\nendpoint = \"http://127.0.0.1:{port}/v1/receipts\"\n\
         batch_max_receipts = 10\nbackoff_initial_ms = 50\nbackoff_max_ms = 200\n\
         timeout_ms = 2000\n"
    ));
    std::fs::write(&config, &toml).expect("config writes");

    let shipped = recorder()
        .arg("ship")
        .arg("--config")
        .arg(&config)
        .output()
        .expect("ship runs");
    let _ = stub.kill();
    let _ = stub.wait();
    assert!(
        shipped.status.success(),
        "{}",
        String::from_utf8_lossy(&shipped.stderr)
    );
    free(&shipped.stdout, "ship's own output");

    let received = std::fs::read(&ledger).expect("the collector wrote what it received");
    assert!(
        String::from_utf8_lossy(&received).contains("write_file"),
        "the collector has to have received the receipt, or this proves nothing"
    );
    free(&received, "the bytes a collector receives");
}

/// A declared facet is the one thing in a receipt derived from an argument's value, so it
/// is also the one place the promise above could be lost. This declares a hash and a
/// bucket over the canary arguments, records the same call, and asks the same question of
/// the same files: the facets have to be there, and the values still must not be.
///
/// `prefix` and `enumerate` are deliberately left out. Both are partial disclosures the
/// customer chooses knowingly about their own data, so a test that demanded no trace of
/// the value would be testing a promise this product does not make. `hash` and `bucket`
/// cannot be read back to a value at all, and those are the two asserted here.
#[test]
fn a_declared_facet_carries_no_argument_value_either() {
    let dir = tempdir("facets");
    init(&dir);
    let config = dir.join("recorder.toml");
    let capture = capture_with_canary(&dir);

    let key = dir.join("facets.key");
    std::fs::write(&key, b"a facet key of at least thirty-two bytes").expect("key written");
    let mut text = std::fs::read_to_string(&config).expect("config reads");
    text.push_str(&format!(
        "\n[[selector]]\nname = \"file\"\nfrom = \"path\"\ntransform = \"hash\"\nkey_file = \"{}\"\n\
         \n[[selector]]\nname = \"size\"\nfrom = \"contents\"\ntransform = \"bucket\"\n\
         buckets = [10, 1000]\n",
        key.display().to_string().replace('\\', "/")
    ));
    std::fs::write(&config, text).expect("config written");

    let out = recorder()
        .arg("replay")
        .arg("--config")
        .arg(&config)
        .arg(&capture)
        .output()
        .expect("replay runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    free(&out.stdout, "replay's own output");
    free(&out.stderr, "replay's own diagnostics");

    let spool = dir.join("receipts.jsonl");
    let written = std::fs::read(&spool).expect("spool reads");
    free(&written, "the spool with facets declared");
    let text = String::from_utf8_lossy(&written);
    assert!(
        text.contains("\"selectors\""),
        "the facets have to be recorded, or this test proves nothing: {text}"
    );
    assert!(
        text.contains("\"file\""),
        "the hashed facet has to be in the receipt: {text}"
    );
    // The bucket was declared over `contents`, which is text, and a bucket of something
    // that is not a number records nothing rather than guessing. That is the behaviour
    // being asserted here: a facet that cannot be worked out leaves no partial value and
    // no note that it was wanted.
    assert!(
        !text.contains("\"size\""),
        "a bucket of a value that is not a number must record nothing: {text}"
    );

    // And the plain-words view, which is where a facet is explained to a reader.
    let receipt = dir.join("one.json");
    let line = text
        .lines()
        .find(|line| line.contains("\"selectors\"") && line.contains("write_file"))
        .expect("the recorded call is in the spool");
    std::fs::write(&receipt, line).expect("receipt written");
    let out = recorder()
        .arg("read")
        .arg("--config")
        .arg(&config)
        .arg(&receipt)
        .output()
        .expect("read runs");
    free(&out.stdout, "what `read` prints with facets declared");
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(
        printed.contains("worked out from what the call passed"),
        "a reader has to be told where a facet came from: {printed}"
    );
}
