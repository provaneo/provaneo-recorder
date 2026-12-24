//! Anchoring: the one check a key holder cannot pass on their own.
//!
//! Everything else the recorder produces is a statement by the tenant's own key. That key
//! establishes who wrote a receipt and that nobody else has altered it, and it is silent
//! about the one party it cannot be used against. Whoever holds it can open the spool,
//! change a receipt, sign it again, recompute every `prev_hash` after it and sign the
//! rest. The result is a history that passes the canonical-form check, the signature
//! check and the chain check, because all three are questions about that key.
//!
//! An anchor asks a different question. The digests of a batch of receipts are hashed
//! into a Merkle tree and the root is sent to a witness, which keeps its own key, stamps
//! the root with its own clock and refuses to sign a second, different root for a range
//! it has already covered. From then on a rewritten receipt has a different digest, so it
//! no longer sits under the root that was witnessed, and the inclusion check fails for
//! anyone who takes the checkpoint from the witness rather than from the tenant.
//!
//! What this does not cover, stated here because it is the first thing a careful reader
//! will ask: a receipt changed between being written and being anchored is changed before
//! anything outside the machine has seen it, and nothing here will show that. Anchoring
//! bounds how long that window is; it does not remove it.

use receipt_core::anchor::{Checkpoint, InclusionProof};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub mod witness;

/// The settings live with the rest of the configuration, so that one file holds every
/// decision an operator makes. Re-exported here because this is the crate that acts on
/// them.
pub use recorder_core::config::AnchorSection as Settings;

/// How far this history has been anchored. Kept beside the spool, in the open, because a
/// reader of the folder is entitled to see what has been sent and what has not.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub log: String,
    /// The last sequence number covered by a witnessed checkpoint.
    pub anchored_to: Option<i64>,
    /// Leaves witnessed so far, which is what makes `index` in an anchor member a
    /// position in the log as a whole rather than within one tree.
    #[serde(default)]
    pub leaves: u64,
    #[serde(default)]
    pub checkpoints: u64,
}

impl State {
    pub fn load(path: &Path, log: &str) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                log: log.to_string(),
                ..Self::default()
            }),
            Err(e) => Err(format!("{}: {e}", path.display())),
            Ok(text) => {
                let state: State = serde_json::from_str(&text)
                    .map_err(|e| format!("{}: not anchor state: {e}", path.display()))?;
                if state.log != log {
                    return Err(format!(
                        "{} holds the anchor state of log {}, and this recorder is configured \
                         for {}",
                        path.display(),
                        state.log,
                        log
                    ));
                }
                Ok(state)
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_string_pretty(self).expect("anchor state serialises"),
        )
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// One receipt from the spool, with the two facts anchoring needs.
#[derive(Debug, Clone)]
pub struct Spooled {
    pub line: String,
    pub receipt_id: String,
    pub sequence: i64,
    pub digest: [u8; 32],
}

/// A batch ready to be witnessed, before anything has left the machine.
#[derive(Debug, Clone)]
pub struct Batch {
    pub receipts: Vec<Spooled>,
    pub root: String,
    pub sequence_from: i64,
    pub sequence_to: i64,
}

impl Batch {
    pub fn tree_size(&self) -> u64 {
        self.receipts.len() as u64
    }

    /// Exactly what will be sent, so that a person can read it before it goes. There is
    /// nothing else: no receipt, no tool name, no argument, no principal.
    pub fn request(&self, log: &str) -> Value {
        json!({
            "log": log,
            "root": self.root,
            "tree_size": self.tree_size(),
            "sequence_from": self.sequence_from,
            "sequence_to": self.sequence_to,
        })
    }
}

/// Reads the spool and returns the receipts, in sequence order, that no checkpoint covers.
///
/// A line the spool holds that is not a receipt stops the run rather than being skipped:
/// a batch that quietly left something out would produce a root that no honest reader can
/// reproduce from the same file.
pub fn unanchored(spool: &Path, anchored_to: Option<i64>) -> Result<Vec<Spooled>, String> {
    let text = match std::fs::read_to_string(spool) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", spool.display())),
        Ok(text) => text,
    };
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|e| format!("{} line {}: not a receipt: {e}", spool.display(), i + 1))?;
        let receipt_id = value
            .get("receipt_id")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{} line {}: no receipt_id", spool.display(), i + 1))?
            .to_string();
        let sequence = value
            .get("sequence")
            .and_then(Value::as_i64)
            .ok_or_else(|| format!("{} line {}: no sequence", spool.display(), i + 1))?;
        if anchored_to.is_some_and(|to| sequence <= to) {
            continue;
        }
        // The digest is taken over the canonical form with `signature` and `anchor`
        // removed, which is why adding an anchor member later cannot disturb it.
        let digest = digest_of(&value);
        out.push(Spooled {
            line: line.to_string(),
            receipt_id,
            sequence,
            digest,
        });
    }
    out.sort_by_key(|s| s.sequence);
    Ok(out)
}

fn digest_of(value: &Value) -> [u8; 32] {
    let mut body = value.clone();
    if let Some(map) = body.as_object_mut() {
        map.remove("signature");
        map.remove("anchor");
    }
    receipt_core::digest::sha256(&receipt_core::jcs::canonicalize(&body))
}

/// Builds the next batch, or says why there is not one.
pub fn next_batch(
    receipts: &[Spooled],
    settings: &Settings,
    anchored_to: Option<i64>,
) -> Result<Batch, String> {
    if receipts.is_empty() {
        return Err("every receipt in the spool is already anchored".into());
    }
    if receipts.len() < settings.min_receipts {
        return Err(format!(
            "{} receipt{} waiting, and this recorder anchors in batches of at least {}",
            receipts.len(),
            if receipts.len() == 1 { " is" } else { "s are" },
            settings.min_receipts
        ));
    }
    let taken = &receipts[..receipts.len().min(settings.max_receipts)];
    let sequence_from = match anchored_to {
        // Ranges are contiguous, so a batch begins where the last one ended even if the
        // first receipt it holds sits further along. The gap is receipts the operator's
        // overflow policy discarded, and leaving it outside the range would hide it.
        Some(to) => to + 1,
        None => taken[0].sequence,
    };
    let digests: Vec<[u8; 32]> = taken.iter().map(|s| s.digest).collect();
    let root = receipt_core::anchor::root(&digests).ok_or("a batch cannot be empty")?;
    Ok(Batch {
        receipts: taken.to_vec(),
        root: receipt_core::digest::prefixed(&root),
        sequence_from,
        sequence_to: taken[taken.len() - 1].sequence,
    })
}

/// Where the anchored evidence is written. Beside the spool, never inside it: the spool
/// is append-only and a running recorder owns it, so anchoring adds files and never
/// rewrites a line.
pub fn folder(spool: &Path) -> PathBuf {
    spool
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("anchors")
}

pub struct Written {
    pub checkpoint_path: PathBuf,
    pub receipts_path: PathBuf,
    pub index_path: PathBuf,
}

/// Writes the checkpoint, the anchored copies of the receipts it covers, and an index
/// line per receipt, then advances the state.
pub fn apply(
    spool: &Path,
    state: &mut State,
    batch: &Batch,
    checkpoint: &Checkpoint,
) -> Result<Written, String> {
    let dir = folder(spool);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

    let digests: Vec<[u8; 32]> = batch.receipts.iter().map(|s| s.digest).collect();
    let mut anchored = String::new();
    let mut index = String::new();
    for (position, receipt) in batch.receipts.iter().enumerate() {
        let proof = receipt_core::anchor::proof_for(&digests, position)
            .ok_or("a receipt fell outside its own batch")?;
        let member = anchor_member(checkpoint, &proof, state.leaves + position as u64);
        let mut value: Value = serde_json::from_str(&receipt.line)
            .map_err(|e| format!("a spooled receipt stopped parsing: {e}"))?;
        value
            .as_object_mut()
            .ok_or("a spooled receipt is not an object")?
            .insert("anchor".into(), member.clone());
        anchored.push_str(&serde_json::to_string(&value).expect("a receipt serialises"));
        anchored.push('\n');
        index.push_str(
            &serde_json::to_string(&json!({
                "receipt_id": receipt.receipt_id,
                "digest": receipt_core::digest::prefixed(&receipt.digest),
                "anchor": member,
            }))
            .expect("an index line serialises"),
        );
        index.push('\n');
    }

    let checkpoint_path = dir.join(format!("{}.checkpoint.json", checkpoint.checkpoint_id));
    let receipts_path = dir.join(format!("{}.receipts.jsonl", checkpoint.checkpoint_id));
    let index_path = dir.join("index.jsonl");

    write_new(&checkpoint_path, &{
        let mut text = serde_json::to_string_pretty(checkpoint).expect("a checkpoint serialises");
        text.push('\n');
        text
    })?;
    write_new(&receipts_path, &anchored)?;
    append(&index_path, &index)?;

    state.anchored_to = Some(batch.sequence_to);
    state.leaves += batch.tree_size();
    state.checkpoints += 1;
    state.save(&dir.join("state.json"))?;

    Ok(Written {
        checkpoint_path,
        receipts_path,
        index_path,
    })
}

fn anchor_member(checkpoint: &Checkpoint, proof: &InclusionProof, index: u64) -> Value {
    // `entry_type` is deliberately absent. It names the entry format a checkpoint uses
    // where it has been mirrored to a public transparency log, and this one has not been.
    // Writing a value there would claim a publication that has not happened.
    let mut member = BTreeMap::new();
    member.insert("log".to_string(), json!(checkpoint.log));
    member.insert("checkpoint_id".to_string(), json!(checkpoint.checkpoint_id));
    member.insert("index".to_string(), json!(index));
    member.insert("logged_at".to_string(), json!(checkpoint.timestamp));
    member.insert(
        "inclusion_proof".to_string(),
        serde_json::to_value(proof).expect("a proof serialises"),
    );
    json!(member)
}

/// Refuses to overwrite. A checkpoint file that already exists under the same identifier
/// means two runs believe they anchored the same batch, and the right answer to that is
/// to stop and let a person look.
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    if path.exists() {
        return Err(format!("{} is already there", path.display()));
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn append(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", path.display()))
}
