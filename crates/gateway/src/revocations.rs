//! The gateway's own answer to the switch.
//!
//! A revocation is the operator's instruction, not a policy outcome, so it is held apart
//! from the policy bundle and acted on in observed mode as well as enforced mode. A
//! customer who presses the switch and then watches the next call go through would be
//! right to stop believing anything else the product says.
//!
//! The list is written to disk before the admin interface answers, so a gateway that
//! restarts comes back with the agent still switched off. A revocation that a restart
//! undoes is not a revocation.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub revoked: bool,
    /// The plan that asked for this, so that every refused call can be traced back to
    /// the revocation that caused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    pub at: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    agents: BTreeMap<String, Entry>,
}

#[derive(Debug)]
pub struct Revocations {
    path: Option<PathBuf>,
    inner: RwLock<BTreeMap<String, Entry>>,
}

impl Default for Revocations {
    fn default() -> Self {
        Self {
            path: None,
            inner: RwLock::new(BTreeMap::new()),
        }
    }
}

impl Revocations {
    /// Reads what an earlier run left behind. A missing file is an empty list; an
    /// unreadable one is an error, because starting with an empty list when a file exists
    /// would quietly let a revoked agent back in.
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::prove_it_can_write(path)?;
        let agents = match std::fs::read_to_string(path) {
            Ok(text) => {
                serde_json::from_str::<Stored>(&text)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .agents
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        Ok(Self {
            path: Some(path.to_path_buf()),
            inner: RwLock::new(agents),
        })
    }

    /// Proves at startup that the list can be written, rather than finding out during an
    /// incident.
    ///
    /// A gateway handed a path inside a directory that does not exist starts cleanly,
    /// answers every call for hours, and then refuses the one switch-off it exists to
    /// carry out. That happened on the first hosted run: `state\` was never created, and
    /// the switch said it could not write its list at the moment somebody needed an agent
    /// off. The directory is made here if it is missing, and if the list still cannot be
    /// written the gateway refuses to start, because a switch that forgets is worse than
    /// a gateway that is plainly not running.
    fn prove_it_can_write(path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "{}: {e}. The switch keeps its list here, so this gateway would not be                      able to switch an agent off.",
                    parent.display()
                )
            })?;
        }
        let probe = path.with_extension("probe");
        std::fs::write(&probe, b"")
            .map_err(|e| {
                format!(
                    "{}: {e}. The switch keeps its list here, so this gateway would not be                      able to switch an agent off.",
                    path.display()
                )
            })
            .and_then(|()| {
                std::fs::remove_file(&probe).map_err(|e| format!("{}: {e}", probe.display()))
            })
    }

    pub fn get(&self, agent: &str) -> Option<Entry> {
        self.inner.read().unwrap().get(agent).cloned()
    }

    /// True while this agent's calls are refused.
    pub fn is_revoked(&self, agent: &str) -> Option<Entry> {
        self.get(agent).filter(|entry| entry.revoked)
    }

    /// Writes the change to disk first, then holds it. The order matters: an answer of
    /// two hundred to the switch has to mean the change survives this process.
    pub fn set(&self, agent: &str, entry: Entry) -> Result<(), String> {
        // Held in memory ONLY once the write has landed. The first hosted run showed why:
        // every write failed because the list's directory was missing, and the gateway
        // went on answering from a memory that held the change it had just refused to
        // make. A gateway that reports a state it told the operator it had not reached
        // is worse than one that cannot write at all.
        let mut held = self.inner.write().unwrap();
        let mut next = held.clone();
        next.insert(agent.to_string(), entry);
        self.persist(&Stored {
            agents: next.clone(),
        })?;
        *held = next;
        Ok(())
    }

    fn persist(&self, stored: &Stored) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let text = serde_json::to_string_pretty(stored).map_err(|e| e.to_string())?;
        let temporary = path.with_extension("tmp");
        let mut file = std::fs::File::create(&temporary)
            .map_err(|e| format!("{}: {e}", temporary.display()))?;
        file.write_all(text.as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(|e| format!("{}: {e}", temporary.display()))?;
        std::fs::rename(&temporary, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn revoked_agents(&self) -> Vec<String> {
        self.inner
            .read()
            .unwrap()
            .iter()
            .filter(|(_, entry)| entry.revoked)
            .map(|(agent, _)| agent.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(revoked: bool) -> Entry {
        Entry {
            revoked,
            plan_id: Some("rvp_test".into()),
            at: "2026-12-25T06:00:00.000Z".into(),
        }
    }

    #[test]
    fn a_directory_the_operator_never_made_is_made_at_startup_rather_than_at_the_switch_off() {
        let dir = std::env::temp_dir().join(format!("provaneo-rev-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let list = dir.join("state").join("revocations.json");
        let held = Revocations::open(&list).expect("a gateway that can write its list");
        held.set("agent:refund-bot", entry(true))
            .expect("the switch can write");
        assert!(list.exists(), "the list was written");
        assert!(
            !list.with_extension("probe").exists(),
            "the startup probe was cleaned up"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_list_that_cannot_be_written_stops_the_gateway_starting() {
        let dir = std::env::temp_dir().join(format!("provaneo-rev-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let blocker = dir.join("not-a-directory");
        std::fs::write(&blocker, b"a file where a directory would have to be").unwrap();
        let said = Revocations::open(&blocker.join("revocations.json"))
            .expect_err("a list under a file is not writable");
        assert!(
            said.contains("switch an agent off"),
            "the refusal says what it costs: {said}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_change_that_could_not_be_written_is_not_held_in_memory_either() {
        let dir = std::env::temp_dir().join(format!("provaneo-rev-gone-{}", std::process::id()));
        let list = dir.join("revocations.json");
        let held = Revocations::open(&list).expect("a writable list");
        held.set("agent:refund-bot", entry(true))
            .expect("the first write lands");
        std::fs::remove_dir_all(&dir).expect("the list's directory goes away mid-run");
        let said = held
            .set("agent:refund-bot", entry(false))
            .expect_err("the write cannot land");
        assert!(said.contains("revocations"), "{said}");
        assert!(
            held.is_revoked("agent:refund-bot").is_some(),
            "the gateway must not answer from a change it could not write"
        );
    }

    #[test]
    fn a_revocation_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("provaneo-rev-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("revocations.json");
        let first = Revocations::open(&path).unwrap();
        first.set("agent-a", entry(true)).unwrap();

        let second = Revocations::open(&path).unwrap();
        assert!(second.is_revoked("agent-a").is_some());
        assert!(second.is_revoked("agent-b").is_none());

        second.set("agent-a", entry(false)).unwrap();
        let third = Revocations::open(&path).unwrap();
        assert!(third.is_revoked("agent-a").is_none());
        assert!(!third.get("agent-a").unwrap().revoked);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unreadable_list_is_refused_rather_than_treated_as_empty() {
        let dir = std::env::temp_dir().join(format!("provaneo-rev-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("revocations.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(Revocations::open(&path).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
