//! The write-ahead spool: one receipt a line, on local disk, with a size cap and the
//! operator's own overflow policy.
//!
//! A receipt that cannot be spooled is a gap in somebody's evidence. The recorder never
//! decides which receipts to lose, it applies the choice the operator wrote down, counts
//! what was lost and says so.

use crate::config::Overflow;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub struct Spool {
    path: PathBuf,
    max_bytes: u64,
    overflow: Overflow,
    written: u64,
    dropped: u64,
    stopped: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Wrote {
    Appended,
    /// Kept out by the overflow policy. The sequence number is still spent, so the gap
    /// shows up as a discontinuity to anyone who verifies the chain later.
    Dropped(Overflow),
}

impl Spool {
    pub fn open(path: &Path, max_bytes: u64, overflow: Overflow) -> Result<Self, String> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self {
            path: path.to_path_buf(),
            max_bytes,
            overflow,
            written: 0,
            dropped: 0,
            stopped: false,
        })
    }

    pub fn written(&self) -> u64 {
        self.written
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// True once `stop` has been applied: in a mediating shape the caller stops traffic.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    pub fn append(&mut self, line: &str) -> Result<Wrote, String> {
        if self.stopped {
            self.dropped += 1;
            return Ok(Wrote::Dropped(Overflow::Stop));
        }
        let size = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        let needed = line.len() as u64 + 1;
        if size + needed > self.max_bytes {
            match self.overflow {
                Overflow::DropNewest => {
                    self.dropped += 1;
                    return Ok(Wrote::Dropped(Overflow::DropNewest));
                }
                Overflow::Stop => {
                    self.stopped = true;
                    self.dropped += 1;
                    return Ok(Wrote::Dropped(Overflow::Stop));
                }
                Overflow::DropOldest => {
                    self.dropped += self.trim(needed)?;
                }
            }
        }
        let file = OpenOptions::new()
            .append(true)
            .open(&self.path)
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        let mut out = BufWriter::new(file);
        out.write_all(line.as_bytes())
            .and_then(|_| out.write_all(b"\n"))
            .and_then(|_| out.flush())
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        self.written += 1;
        Ok(Wrote::Appended)
    }

    /// Drops whole receipts from the front until the new one fits. The shipper will own
    /// this once there is a shipper; until then it is a rewrite, which is honest at
    /// spool sizes measured in tens of megabytes and would not be at gigabytes.
    fn trim(&mut self, needed: u64) -> Result<u64, String> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("{}: {e}", self.path.display()))?;
        let mut lines: Vec<&str> = text.lines().collect();
        let mut dropped = 0;
        let mut size: u64 = lines.iter().map(|l| l.len() as u64 + 1).sum();
        while !lines.is_empty() && size + needed > self.max_bytes {
            size -= lines.remove(0).len() as u64 + 1;
            dropped += 1;
        }
        let mut file =
            File::create(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
        for line in lines {
            writeln!(file, "{line}").map_err(|e| format!("{}: {e}", self.path.display()))?;
        }
        Ok(dropped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("recorder-spool-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("receipts.jsonl")
    }

    #[test]
    fn appends_a_line_per_receipt() {
        let path = tmp("append");
        let mut spool = Spool::open(&path, 1024, Overflow::Stop).unwrap();
        assert_eq!(spool.append("{\"a\":1}").unwrap(), Wrote::Appended);
        assert_eq!(spool.append("{\"a\":2}").unwrap(), Wrote::Appended);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert_eq!(spool.written(), 2);
    }

    #[test]
    fn stop_stops_and_stays_stopped() {
        let path = tmp("stop");
        let mut spool = Spool::open(&path, 12, Overflow::Stop).unwrap();
        assert_eq!(spool.append("{\"a\":1}").unwrap(), Wrote::Appended);
        assert_eq!(
            spool.append("{\"a\":2}").unwrap(),
            Wrote::Dropped(Overflow::Stop)
        );
        assert!(spool.stopped());
        assert_eq!(
            spool.append("{\"a\":3}").unwrap(),
            Wrote::Dropped(Overflow::Stop)
        );
        assert_eq!(spool.dropped(), 2);
    }

    #[test]
    fn drop_newest_keeps_the_history() {
        let path = tmp("newest");
        let mut spool = Spool::open(&path, 12, Overflow::DropNewest).unwrap();
        spool.append("{\"a\":1}").unwrap();
        spool.append("{\"a\":2}").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim(), "{\"a\":1}");
        assert_eq!(spool.dropped(), 1);
    }

    #[test]
    fn drop_oldest_keeps_recording() {
        let path = tmp("oldest");
        let mut spool = Spool::open(&path, 12, Overflow::DropOldest).unwrap();
        spool.append("{\"a\":1}").unwrap();
        spool.append("{\"a\":2}").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim(), "{\"a\":2}");
        assert_eq!(spool.dropped(), 1);
        assert_eq!(spool.written(), 2);
    }
}
