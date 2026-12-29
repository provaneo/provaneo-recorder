//! Anchoring, end to end, against a witness that behaves the way the real one does:
//! it signs with its own key, and it refuses a second, different root for a range it has
//! already covered.
//!
//! The witness here is a few lines rather than the deployed service, so what these tests
//! prove is the recorder's half: that a batch is hashed the way the format says, that the
//! anchor it writes checks out, and that a refusal reaches the operator instead of being
//! retried for ever.

use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use receipt_core::anchor::Checkpoint;
use recorder_anchor::witness::{Outcome, Submit};
use recorder_anchor::{Settings, State};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const LOG_KEY: [u8; 32] = [
    0x11, 0x9e, 0x44, 0x02, 0xd3, 0x7a, 0x68, 0xbf, 0x5c, 0x21, 0x90, 0xe7, 0x46, 0x3b, 0xaa, 0x18,
    0x72, 0x05, 0xcd, 0x81, 0x6f, 0x34, 0x59, 0xe2, 0x0b, 0x97, 0x42, 0xd6, 0x1a, 0x88, 0x73, 0x2f,
];

/// Signs what it is sent and keeps one root a range, which is the whole of the witness's
/// behaviour that the recorder depends on.
#[derive(Default)]
struct Witness {
    held: RefCell<Vec<Checkpoint>>,
}

impl Submit for Witness {
    fn submit(&self, _endpoint: &str, _token: Option<&str>, request: &Value) -> Outcome {
        let from = request["sequence_from"].as_i64().expect("a sequence_from");
        let root = request["root"].as_str().expect("a root").to_string();
        if let Some(held) = self
            .held
            .borrow()
            .iter()
            .find(|c| c.sequence_from == from)
            .cloned()
        {
            if held.root == root {
                return Outcome::Witnessed {
                    checkpoint: Box::new(held),
                    repeat: true,
                };
            }
            return Outcome::Conflict {
                message: "a different root for a range already witnessed".into(),
                held: Some(Box::new(held)),
                body: json!({}),
            };
        }
        let n = self.held.borrow().len();
        // Built as a document rather than as a struct, because that is what the witness
        // signs and what a reader checks. `witness_region` is a member no version of the
        // reader models, and it is here on purpose: the day the real service learns a
        // field, everything downstream of this must carry it through untouched.
        let mut document = json!({
            "schema": "checkpoint/v1",
            "checkpoint_id": format!("ckpt_{n:08}"),
            "log": request["log"].as_str().expect("a log"),
            "root": root,
            "tree_size": request["tree_size"].as_u64().expect("a tree_size"),
            "sequence_from": from,
            "sequence_to": request["sequence_to"].as_i64().expect("a sequence_to"),
            "timestamp": format!("2026-12-24T09:0{n}:00.000Z"),
            "witness_region": "ap-south-1",
            "signature": {
                "alg": receipt_core::keys::ALG,
                "key_id": "test-witness/2026",
                "value": "",
            },
        });
        use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
        let key = SigningKey::from_slice(&LOG_KEY).expect("a fixed test key");
        let body = {
            let mut body = document.clone();
            body.as_object_mut().expect("an object").remove("signature");
            receipt_core::jcs::canonicalize(&body)
        };
        let signature: Signature = key.sign(&body);
        document["signature"]["value"] = json!(B64.encode(signature.to_bytes()));
        let c: Checkpoint = serde_json::from_value(document).expect("a checkpoint");
        self.held.borrow_mut().push(c.clone());
        Outcome::Witnessed {
            checkpoint: Box::new(c),
            repeat: false,
        }
    }
}

fn log_jwk() -> receipt_core::keys::Jwk {
    use base64::Engine as _;
    let key = SigningKey::from_slice(&LOG_KEY).expect("a fixed test key");
    let point = key.verifying_key().as_affine().to_encoded_point(false);
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    receipt_core::keys::Jwk {
        kty: "EC".into(),
        crv: "P-256".into(),
        x: url.encode(point.x().expect("an x")),
        y: url.encode(point.y().expect("a y")),
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("provaneo-anchor-{name}"));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
    fn spool(&self) -> PathBuf {
        self.0.join("receipts.jsonl")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TENANT_KEY: [u8; 32] = [
    0x4d, 0x2b, 0x1c, 0x9a, 0x7f, 0x30, 0x55, 0xe1, 0x08, 0xba, 0xc3, 0x61, 0x92, 0x4e, 0xd7, 0x15,
    0x86, 0x2a, 0xf0, 0x39, 0x5b, 0xcc, 0x14, 0x77, 0xa8, 0x61, 0x0d, 0xe3, 0x29, 0x94, 0x6b, 0x52,
];

/// A spool of signed receipts, linked, as the recorder writes them.
fn spool(path: &Path, params: &[&str]) {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let key = SigningKey::from_slice(&TENANT_KEY).expect("a fixed test key");
    let mut prev = receipt_core::digest::GENESIS.to_string();
    let mut text = String::new();
    for (i, hash) in params.iter().enumerate() {
        let body = json!({
            "schema": "receipt/v1",
            "receipt_id": format!("01TEST{i:020}"),
            "tenant_id": "ten_test",
            "sequence": i,
            "prev_hash": prev,
            "issued_at": "2026-12-24T09:00:00.000Z",
            "action": { "protocol": "mcp/2026-07-28", "tool": "write_file", "params_hash": hash },
            "principal": { "type": "system" },
        });
        let canonical = receipt_core::jcs::canonicalize(&body);
        prev = receipt_core::digest::prefixed(&receipt_core::digest::sha256(&canonical));
        let signature: Signature = key.sign(&canonical);
        let mut receipt = body;
        receipt["signature"] = json!({
            "alg": receipt_core::keys::ALG,
            "canonicalization": receipt_core::keys::CANONICALIZATION,
            "key_id": "ten_test/2026-12",
            "value": B64.encode(signature.to_bytes()),
        });
        text.push_str(&receipt.to_string());
        text.push('\n');
    }
    std::fs::write(path, text).expect("a spool");
}

fn settings() -> Settings {
    Settings {
        witness: "http://witness.invalid".into(),
        log: "test-log".into(),
        token_file: None,
        min_receipts: 1,
        max_receipts: 1000,
        timeout_ms: 1000,
    }
}

const A: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
const B: &str = "sha256:2222222222222222222222222222222222222222222222222222222222222222";

fn anchor_once(folder: &Folder, witness: &Witness) -> Result<Checkpoint, String> {
    let dir = recorder_anchor::folder(&folder.spool());
    let mut state = State::load(&dir.join("state.json"), "test-log")?;
    let waiting = recorder_anchor::unanchored(&folder.spool(), state.anchored_to)?;
    let batch = recorder_anchor::next_batch(&waiting, &settings(), state.anchored_to)?;
    match witness.submit("", None, &batch.request("test-log")) {
        Outcome::Witnessed { checkpoint, .. } => {
            recorder_anchor::apply(&folder.spool(), &mut state, &batch, &checkpoint)?;
            Ok(*checkpoint)
        }
        Outcome::Conflict { message, .. } => Err(format!("conflict: {message}")),
        Outcome::Refused(m) | Outcome::Retry(m) => Err(m),
    }
}

#[test]
fn an_anchored_batch_verifies_against_the_witness_checkpoint() {
    let folder = Folder::new("verifies");
    spool(&folder.spool(), &[A, A, A, A, A]);
    let witness = Witness::default();
    let checkpoint = anchor_once(&folder, &witness).expect("a checkpoint");

    let dir = recorder_anchor::folder(&folder.spool());
    let anchored =
        std::fs::read_to_string(dir.join(format!("{}.receipts.jsonl", checkpoint.checkpoint_id)))
            .expect("the anchored receipts");
    let segment: Vec<receipt_core::Receipt> = anchored
        .lines()
        .map(receipt_core::Receipt::from_json)
        .collect::<Result<_, _>>()
        .expect("receipts");
    assert_eq!(segment.len(), 5);

    // Read back from the file rather than kept from the answer, because what a reader
    // will be handed is the file. A member the reader does not model must survive being
    // stored: the signature covers the document the witness wrote, so dropping a member
    // on the way to disk turns a sound checkpoint into one that no reader can check.
    let stored =
        std::fs::read_to_string(dir.join(format!("{}.checkpoint.json", checkpoint.checkpoint_id)))
            .expect("the checkpoint file");
    assert!(
        stored.contains("witness_region"),
        "a member the reader does not model was lost on the way to disk: {stored}"
    );
    let checkpoint: receipt_core::anchor::Checkpoint =
        serde_json::from_str(&stored).expect("the stored checkpoint parses");

    let trust = receipt_core::keys::TrustRoot {
        schema: "trust-root/v1".into(),
        issued_at: "2026-12-24T00:00:00Z".into(),
        keys: vec![],
        logs: vec![receipt_core::keys::LogEntry {
            log: "test-log".into(),
            origin: None,
            alg: receipt_core::keys::ALG.into(),
            public_key: log_jwk(),
        }],
    };
    for r in &segment {
        let report = receipt_core::verify::verify(&receipt_core::verify::Inputs {
            receipt: r,
            trust_root: Some(&trust),
            segment: Some(&segment),
            checkpoint: Some(&checkpoint),
        });
        let inclusion = report
            .checks
            .iter()
            .find(|c| c.name == "inclusion")
            .expect("an inclusion check");
        assert_eq!(inclusion.verdict, "proved", "{:?}", inclusion.notes);
    }
}

/// The request is the whole of what leaves the machine, so it is asserted member by
/// member. A new member here would be a new thing sent to a third party, and that is a
/// decision, not a detail.
#[test]
fn nothing_but_a_root_and_a_range_leaves_the_machine() {
    let folder = Folder::new("request");
    spool(&folder.spool(), &[A, A, A]);
    let waiting = recorder_anchor::unanchored(&folder.spool(), None).expect("the spool");
    let batch = recorder_anchor::next_batch(&waiting, &settings(), None).expect("a batch");
    let request = batch.request("test-log");

    // Sorted here rather than taken as they come. Whether serde_json keeps insertion
    // order depends on the `preserve_order` feature, and in this workspace another crate
    // turns it on, so the order a map yields changes with what else is being built. It
    // does not affect a signature, because the canonicaliser sorts member names itself
    // rather than trusting the map, but it does affect a test that compares a list.
    let mut members: Vec<&str> = request
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    members.sort_unstable();
    assert_eq!(
        members,
        ["log", "root", "sequence_from", "sequence_to", "tree_size"]
    );
    let text = request.to_string();
    for leaked in [
        "write_file",
        "params_hash",
        "receipt_id",
        "ten_test",
        "principal",
    ] {
        assert!(!text.contains(leaked), "{leaked} is in the request");
    }
}

#[test]
fn the_second_batch_starts_where_the_first_one_ended() {
    let folder = Folder::new("append");
    spool(&folder.spool(), &[A, A, A]);
    let witness = Witness::default();
    let first = anchor_once(&folder, &witness).expect("a first checkpoint");
    assert_eq!((first.sequence_from, first.sequence_to), (0, 2));

    spool_more(&folder.spool(), 3, &[A, A]);
    let second = anchor_once(&folder, &witness).expect("a second checkpoint");
    assert_eq!((second.sequence_from, second.sequence_to), (3, 4));
    assert_ne!(first.root, second.root);
    assert!(recorder_anchor::folder(&folder.spool())
        .join("ckpt_00000001.receipts.jsonl")
        .exists());
}

#[test]
fn a_rewritten_batch_is_refused_by_the_witness() {
    let honest = Folder::new("refused-honest");
    spool(&honest.spool(), &[A, A, A]);
    let witness = Witness::default();
    anchor_once(&honest, &witness).expect("a checkpoint");

    // The same history with one value changed, offered under the same log and range.
    let rewritten = Folder::new("refused-rewritten");
    spool(&rewritten.spool(), &[A, B, A]);
    let waiting = recorder_anchor::unanchored(&rewritten.spool(), None).expect("the spool");
    let batch = recorder_anchor::next_batch(&waiting, &settings(), None).expect("a batch");
    match witness.submit("", None, &batch.request("test-log")) {
        Outcome::Conflict { held, .. } => {
            let held = held.expect("the witness says what it holds");
            assert_ne!(held.root, batch.root);
            assert_eq!((held.sequence_from, held.sequence_to), (0, 2));
        }
        _ => panic!("the witness should refuse a second root for a range it has covered"),
    }
}

/// An interrupted attempt must be repeatable, or a network blip would leave a stretch of
/// history permanently unanchorable.
#[test]
fn asking_again_for_the_same_batch_is_not_a_conflict() {
    let folder = Folder::new("retry");
    spool(&folder.spool(), &[A, A]);
    let witness = Witness::default();
    let waiting = recorder_anchor::unanchored(&folder.spool(), None).expect("the spool");
    let batch = recorder_anchor::next_batch(&waiting, &settings(), None).expect("a batch");
    let request = batch.request("test-log");

    match witness.submit("", None, &request) {
        Outcome::Witnessed { repeat, .. } => assert!(!repeat),
        _ => panic!("the first attempt should be witnessed"),
    }
    match witness.submit("", None, &request) {
        Outcome::Witnessed { repeat, .. } => assert!(repeat),
        _ => panic!("the same batch again should be the same checkpoint"),
    }
}

#[test]
fn anchoring_adds_files_and_never_rewrites_the_spool() {
    let folder = Folder::new("untouched");
    spool(&folder.spool(), &[A, A, A]);
    let before = std::fs::read(folder.spool()).expect("the spool");
    anchor_once(&folder, &Witness::default()).expect("a checkpoint");
    let after = std::fs::read(folder.spool()).expect("the spool");
    assert_eq!(
        before, after,
        "the spool is append-only and anchoring is not an append"
    );
}

#[test]
fn a_batch_below_the_minimum_waits() {
    let folder = Folder::new("minimum");
    spool(&folder.spool(), &[A, A]);
    let waiting = recorder_anchor::unanchored(&folder.spool(), None).expect("the spool");
    let mut settings = settings();
    settings.min_receipts = 10;
    let reason = recorder_anchor::next_batch(&waiting, &settings, None).unwrap_err();
    assert!(reason.contains("batches of at least 10"), "{reason}");
}

fn spool_more(path: &Path, from: usize, params: &[&str]) {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    use std::io::Write as _;
    let key = SigningKey::from_slice(&TENANT_KEY).expect("a fixed test key");
    let existing = std::fs::read_to_string(path).expect("the spool");
    let last: Value = serde_json::from_str(existing.lines().last().expect("a line")).expect("json");
    let mut body_without = last.clone();
    body_without
        .as_object_mut()
        .expect("an object")
        .remove("signature");
    let mut prev = receipt_core::digest::prefixed(&receipt_core::digest::sha256(
        &receipt_core::jcs::canonicalize(&body_without),
    ));
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("the spool");
    for (offset, hash) in params.iter().enumerate() {
        let i = from + offset;
        let body = json!({
            "schema": "receipt/v1",
            "receipt_id": format!("01TEST{i:020}"),
            "tenant_id": "ten_test",
            "sequence": i,
            "prev_hash": prev,
            "issued_at": "2026-12-24T09:00:00.000Z",
            "action": { "protocol": "mcp/2026-07-28", "tool": "write_file", "params_hash": hash },
            "principal": { "type": "system" },
        });
        let canonical = receipt_core::jcs::canonicalize(&body);
        prev = receipt_core::digest::prefixed(&receipt_core::digest::sha256(&canonical));
        let signature: Signature = key.sign(&canonical);
        let mut receipt = body;
        receipt["signature"] = json!({
            "alg": receipt_core::keys::ALG,
            "canonicalization": receipt_core::keys::CANONICALIZATION,
            "key_id": "ten_test/2026-12",
            "value": B64.encode(signature.to_bytes()),
        });
        writeln!(file, "{receipt}").expect("an append");
    }
}
