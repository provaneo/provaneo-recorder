//! The cursor: how far into the spool the far side has confirmed.
//!
//! It is written after an acceptance and never before, so the worst a crash can do is
//! send a batch twice. Ingest deduplicates by `receipt_id`, which is why that is the
//! safe direction to fail in.
//!
//! What it holds is a chain sequence rather than a position in the file. A spool is one
//! tenant's chain, so the sequence orders every line in it, and it goes on ordering them
//! after the overflow policy has dropped receipts from the front and rewritten the file.
//! A byte offset does not: the same offset means a different receipt once the file has
//! been rewritten, and the shipper would skip the receipts that moved below it without
//! ever having sent them.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cursor {
    /// The chain sequence of the last receipt the far side accepted. `None` means
    /// nothing has been accepted yet, so the whole spool is still to send.
    #[serde(default)]
    pub last_sequence: Option<u64>,
    pub shipped: u64,
    /// Only ever read: a cursor written by a version that counted bytes. It is turned
    /// into a sequence on the next run and then stops being written.
    #[serde(default, skip_serializing)]
    pub offset: usize,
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

    /// Reads a byte-counting cursor as a sequence, by finding the last receipt that sat
    /// below the old offset. Where the spool has since been trimmed past that point the
    /// answer is `None`, which sends the spool again rather than skipping it: ingest
    /// deduplicates, and that is the direction this whole file fails in.
    pub fn migrate(&mut self, spool: &str) {
        if self.last_sequence.is_some() || self.offset == 0 {
            return;
        }
        if self.offset > spool.len() {
            // The file is shorter than the offset, so the spool has been rewritten and
            // nothing here says which of the receipts still in it were sent.
            self.offset = 0;
            return;
        }
        let mut at = 0usize;
        let mut last = None;
        for line in spool.lines() {
            if at >= self.offset {
                break;
            }
            at += line.len() + 1;
            if let Some(sequence) = sequence_of(line) {
                last = Some(sequence);
            }
        }
        self.last_sequence = last;
        self.offset = 0;
    }

    /// `end` is the sequence of the last receipt in the batch, which is `None` only if
    /// the batch held nothing that could be ordered.
    pub fn advance(&mut self, end: Option<u64>, receipts: u64) {
        if end.is_some() {
            self.last_sequence = end;
        }
        self.shipped += receipts;
    }

    /// Whether this receipt is still to send.
    pub fn is_ahead(&self, sequence: u64) -> bool {
        match self.last_sequence {
            Some(last) => sequence > last,
            None => true,
        }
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

/// The chain sequence of one spooled line, or `None` if the line is not a receipt.
pub fn sequence_of(line: &str) -> Option<u64> {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()?
        .get("sequence")?
        .as_u64()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOOL: &str = concat!(
        "{\"receipt_id\":\"r0\",\"sequence\":0}\n",
        "{\"receipt_id\":\"r1\",\"sequence\":1}\n",
        "{\"receipt_id\":\"r2\",\"sequence\":2}\n"
    );

    #[test]
    fn an_old_cursor_becomes_the_sequence_it_was_pointing_past() {
        let mut cursor = Cursor {
            offset: 66, // the first two lines, each 33 bytes with its newline
            shipped: 2,
            last_sequence: None,
        };
        cursor.migrate(SPOOL);
        assert_eq!(cursor.last_sequence, Some(1));
        assert_eq!(cursor.offset, 0, "it is not read a second time");
    }

    #[test]
    fn an_old_cursor_past_a_trimmed_spool_sends_again_rather_than_skips() {
        let mut cursor = Cursor {
            offset: 4096,
            shipped: 120,
            last_sequence: None,
        };
        cursor.migrate(SPOOL);
        assert_eq!(
            cursor.last_sequence, None,
            "the file is shorter than the offset, so the spool was rewritten and the \
             whole of what is left is sent again rather than skipped"
        );
    }

    #[test]
    fn a_line_that_is_not_a_receipt_has_no_sequence() {
        assert_eq!(sequence_of("not json"), None);
        assert_eq!(sequence_of("{\"receipt_id\":\"r0\"}"), None);
        assert_eq!(sequence_of("{\"sequence\":7}"), Some(7));
    }
}
