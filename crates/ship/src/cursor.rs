//! The cursor: how far into the spool the far side has confirmed.
//!
//! It is written after an acceptance and never before, so the worst a crash can do is
//! send a batch twice. Ingest deduplicates by `receipt_id`, which is why that is the
//! safe direction to fail in.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cursor {
    /// Byte offset into the spool file, counting the newline after each receipt.
    pub offset: usize,
    pub shipped: u64,
}

impl Cursor {
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| format!("{}: not a cursor: {e}", path.display())),
        }
    }

    pub fn advance(&mut self, offset: usize, receipts: u64) {
        self.offset = offset;
        self.shipped += receipts;
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(
            &tmp,
            serde_json::to_string_pretty(self).expect("a cursor serialises"),
        )
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }
}
