//! The chain: where a receipt gets its position, its link backwards and its signature.
//!
//! Position and link are assigned together, in one place, so that a holder of any two
//! receipts can see a gap without asking anybody. The state is one small file beside the
//! spool, written to a temporary name and renamed, so an interrupted write cannot leave
//! a half-written head.

use crate::config::Config;
use crate::record::{Decision, Recorder};
use crate::sign::Key;
use crate::spool::{Spool, Wrote};
use crate::{time, ulid, Observed};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    pub tenant_id: String,
    /// The sequence number of the last receipt created, or absent before the first one.
    pub sequence: Option<u64>,
    pub head: String,
}

impl State {
    fn genesis(tenant_id: &str) -> Self {
        Self {
            tenant_id: tenant_id.to_string(),
            sequence: None,
            head: receipt_core::digest::GENESIS.to_string(),
        }
    }

    fn load(path: &Path, tenant_id: &str) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::genesis(tenant_id)),
            Err(e) => Err(format!("{}: {e}", path.display())),
            Ok(text) => {
                let state: State = serde_json::from_str(&text)
                    .map_err(|e| format!("{}: not chain state: {e}", path.display()))?;
                if state.tenant_id != tenant_id {
                    return Err(format!(
                        "{} holds the chain of tenant {}, and this recorder is configured for {}",
                        path.display(),
                        state.tenant_id,
                        tenant_id
                    ));
                }
                Ok(state)
            }
        }
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_string_pretty(self).expect("state serialises"),
        )
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
}

pub struct Chain {
    recorder: Recorder,
    key: Key,
    spool: Spool,
    state: State,
    state_path: PathBuf,
}

pub struct Recorded {
    pub receipt: Value,
    pub digest: String,
    pub sequence: u64,
    pub wrote: Wrote,
}

impl Chain {
    pub fn open(config: &Config) -> Result<Self, String> {
        let key = Key::load(&config.tenant.private_key, &config.key_id())?;
        let spool = Spool::open(
            &config.spool.path,
            config.spool.max_bytes,
            config.overflow(),
        )?;
        let state_path = config.spool.path.with_file_name("chain.json");
        let state = State::load(&state_path, &config.tenant.id)?;
        Ok(Self {
            recorder: Recorder::new(config),
            key,
            spool,
            state,
            state_path,
        })
    }

    pub fn head(&self) -> &str {
        &self.state.head
    }

    pub fn spool(&self) -> &Spool {
        &self.spool
    }

    /// The receipt that would be written, unsigned and without a chain position. This is
    /// what dry run prints: it costs the caller nothing and advances nothing.
    pub fn preview(&self, observed: &Observed, decision: Option<&Decision>) -> Value {
        self.recorder.body(
            observed,
            "(assigned when recorded)",
            &time::now(),
            self.state.sequence.map(|s| s + 1).unwrap_or(0),
            &self.state.head,
            decision,
        )
    }

    /// Assigns the position, signs, and hands the record to the spool.
    ///
    /// The sequence number is spent whether or not the spool accepts the line. A receipt
    /// the operator's overflow policy discarded is a gap in the evidence, and the next
    /// receipt's `prev_hash` should show that gap rather than close over it. A loss at
    /// the tip is the one case the chain cannot show, which is what the anchor is for.
    pub fn record(
        &mut self,
        observed: &Observed,
        decision: Option<&Decision>,
    ) -> Result<Recorded, String> {
        let ms = time::now_ms();
        let sequence = self.state.sequence.map(|s| s + 1).unwrap_or(0);
        let body = self.recorder.body(
            observed,
            &ulid::new(ms),
            &time::rfc3339_ms(ms),
            sequence,
            &self.state.head,
            decision,
        );

        let canonical = receipt_core::jcs::canonicalize(&body);
        let digest = receipt_core::digest::prefixed(&receipt_core::digest::sha256(&canonical));

        let mut receipt = body;
        receipt["signature"] = self.key.signature(&canonical);

        self.state.sequence = Some(sequence);
        self.state.head = digest.clone();
        self.state.save(&self.state_path)?;

        let line = serde_json::to_string(&receipt).expect("a receipt serialises");
        let wrote = self.spool.append(&line)?;

        Ok(Recorded {
            receipt,
            digest,
            sequence,
            wrote,
        })
    }
}
