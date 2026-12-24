//! Configuration: one declarative file, validated on load, with no silent defaults for
//! the decisions that belong to the customer.
//!
//! The two fields with no default are `fail_mode` and the spool's `overflow`. Both
//! decide what happens to somebody else's traffic and somebody else's evidence, so the
//! recorder refuses to start rather than choose for them.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;

pub const SCHEMA: &str = "recorder/v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema: String,
    pub recorder: RecorderSection,
    pub tenant: TenantSection,
    #[serde(default)]
    pub policy: PolicySection,
    pub spool: SpoolSection,
    /// Absent means the receipts stay on this machine. That is a working deployment,
    /// not a half-finished one: a tenant keeping its own ledger ships nowhere.
    #[serde(default)]
    pub ship: Option<ShipSection>,
    #[serde(default)]
    pub principal: PrincipalSection,
    /// Absent means nothing is anchored, and nothing at all leaves this machine. Present
    /// means a root and a sequence range are sent to the witness named here, and nothing
    /// else: see `AnchorSection`.
    #[serde(default)]
    pub anchor: Option<AnchorSection>,
}

/// What a tenant has to decide before a single byte leaves the machine for a witness.
///
/// A receipt signed by the tenant's own key cannot speak against the holder of that key.
/// Anchoring is how that gap is closed: the digests of a batch are hashed into a Merkle
/// tree and the root is countersigned by a party the tenant does not control. The five
/// values that leave are the log name, the root, the number of leaves and the two
/// sequence numbers the batch covers. No receipt, no tool, no argument, no person.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorSection {
    /// The witness, as a URL. There is no default, because a default would be a default
    /// to sending something somewhere.
    pub witness: String,
    /// The name this history is anchored under, and the only tenant-chosen string the
    /// witness ever sees. It need not be the customer's name, and should not be.
    pub log: String,
    /// A file holding the bearer token, read before every attempt, so a rotated token
    /// needs no restart.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    /// Do not anchor a batch smaller than this.
    #[serde(default = "default_min_batch")]
    pub min_receipts: usize,
    #[serde(default = "default_max_batch")]
    pub max_receipts: usize,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_min_batch() -> usize {
    1
}

fn default_max_batch() -> usize {
    1000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecorderSection {
    pub shape: Shape,
    /// No default. See `Missing::FailMode`.
    pub fail_mode: Option<FailMode>,
    /// The system the action lands in. The join key a revocation plan is built on.
    pub estate: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Records beside the traffic without standing in its path.
    Tap,
    /// Stands in the path of one agent's calls.
    Sidecar,
    /// Stands in the path of many agents' calls.
    Gateway,
    /// Linked into the agent's own process.
    Library,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailMode {
    /// Policy cannot be evaluated: the action proceeds and the receipt says so.
    FailOpen,
    /// Policy cannot be evaluated: the action is refused and the receipt says so.
    FailClosed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TenantSection {
    pub id: String,
    /// The key epoch, as it appears after the slash in `key_id`.
    pub epoch: String,
    pub private_key: PathBuf,
    /// Where the trust root for this tenant's keys lives, so `verify` can find it without
    /// being told. Optional, because a recorder does not need it to record.
    pub trust_root: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySection {
    pub mode: PolicyMode,
    /// Absent until a bundle is supplied. Enforced mode without one is refused on load.
    #[serde(default)]
    pub bundle: Option<PathBuf>,
}

impl Default for PolicySection {
    fn default() -> Self {
        Self {
            mode: PolicyMode::Observed,
            bundle: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyMode {
    /// Decisions are recorded and nothing is refused.
    Observed,
    /// Decisions are recorded and a deny is acted on.
    Enforced,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpoolSection {
    pub path: PathBuf,
    #[serde(default = "default_cap")]
    pub max_bytes: u64,
    /// No default. See `Missing::Overflow`.
    pub overflow: Option<Overflow>,
}

fn default_cap() -> u64 {
    64 * 1024 * 1024
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Overflow {
    /// Keep recording and lose the oldest unshipped receipts.
    DropOldest,
    /// Keep the history and lose the newest receipts.
    DropNewest,
    /// Record nothing further and raise it. In a mediating shape this stops traffic.
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShipSection {
    pub endpoint: String,
    /// A file holding the current bearer token, read before every attempt so that a
    /// rotated short-lived token needs no restart.
    #[serde(default)]
    pub token_file: Option<PathBuf>,
    #[serde(default = "default_batch_receipts")]
    pub batch_max_receipts: usize,
    #[serde(default = "default_batch_bytes")]
    pub batch_max_bytes: usize,
    #[serde(default = "default_backoff_initial")]
    pub backoff_initial_ms: u64,
    #[serde(default = "default_backoff_max")]
    pub backoff_max_ms: u64,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    /// How often the recorder ships while it is running.
    #[serde(default = "default_interval")]
    pub interval_ms: u64,
}

fn default_batch_receipts() -> usize {
    100
}

fn default_batch_bytes() -> usize {
    1024 * 1024
}

fn default_backoff_initial() -> u64 {
    500
}

fn default_backoff_max() -> u64 {
    60_000
}

fn default_timeout() -> u64 {
    10_000
}

fn default_interval() -> u64 {
    5_000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrincipalSection {
    /// `system` unless the deployment can name the human. Never inferred from traffic.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub idp: Option<String>,
    #[serde(default)]
    pub delegation_id: Option<String>,
}

impl Default for PrincipalSection {
    fn default() -> Self {
        Self {
            kind: "system".into(),
            subject: None,
            idp: None,
            delegation_id: None,
        }
    }
}

/// A missing decision, and what the operator is being asked. One line each, because an
/// error that explains itself is read and an error that does not is pasted into a search
/// box.
pub enum Missing {
    FailMode,
    Overflow,
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Missing::FailMode => write!(
                f,
                "recorder.fail_mode is not set, and there is no default.\n\
                 fail_open: when policy cannot be evaluated the action proceeds and the receipt records not_evaluated.\n\
                 fail_closed: when policy cannot be evaluated the action is refused and the receipt records not_evaluated."
            ),
            Missing::Overflow => write!(
                f,
                "spool.overflow is not set, and there is no default.\n\
                 drop_oldest: recording continues and the oldest unshipped receipts are lost.\n\
                 drop_newest: the history is kept and new receipts are lost.\n\
                 stop: nothing further is recorded, which in a mediating shape stops traffic."
            ),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut config = Self::parse(&text)?;
        // Every path in a configuration is read as relative to the configuration itself, so
        // a folder set up here still works when the recorder is started from somewhere else.
        if let Some(base) = path.parent().filter(|base| !base.as_os_str().is_empty()) {
            config.resolve_against(base);
        }
        Ok(config)
    }

    fn resolve_against(&mut self, base: &std::path::Path) {
        fn beside(base: &std::path::Path, path: &mut PathBuf) {
            if path.is_relative() {
                *path = base.join(&*path);
            }
        }
        beside(base, &mut self.tenant.private_key);
        beside(base, &mut self.spool.path);
        for path in [
            self.tenant.trust_root.as_mut(),
            self.policy.bundle.as_mut(),
            self.ship.as_mut().and_then(|ship| ship.token_file.as_mut()),
        ]
        .into_iter()
        .flatten()
        {
            beside(base, path);
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!(
                "configuration schema is {}, expected {SCHEMA}",
                self.schema
            ));
        }
        if self.recorder.fail_mode.is_none() {
            return Err(Missing::FailMode.to_string());
        }
        if self.spool.overflow.is_none() {
            return Err(Missing::Overflow.to_string());
        }
        if self.policy.mode == PolicyMode::Enforced && self.policy.bundle.is_none() {
            return Err(
                "policy.mode is enforced and no bundle is configured. Enforced mode with no \
                 bundle would mean an implicit allow, which this recorder does not have."
                    .into(),
            );
        }
        if self.policy.mode == PolicyMode::Enforced && self.recorder.shape == Shape::Tap {
            return Err(
                "policy.mode is enforced and recorder.shape is tap. A tap forwards traffic and \
                 can never refuse an action. Enforcement needs the sidecar or gateway shape."
                    .into(),
            );
        }
        // The same reason, for the other half of the same promise. fail_closed means an
        // action is refused when the rules cannot be evaluated, and a tap cannot refuse
        // anything, so this pair would record a stop that never happened.
        if self.recorder.fail_mode == Some(FailMode::FailClosed)
            && self.recorder.shape == Shape::Tap
        {
            return Err(
                "fail_mode is fail_closed and recorder.shape is tap. fail_closed means the \
                 action is refused when your rules cannot be evaluated, and a tap can never \
                 refuse an action, so the receipt would say an action was stopped that in fact \
                 went ahead. Use fail_open with a tap, or the sidecar or gateway shape."
                    .into(),
            );
        }
        if let Some(ship) = &self.ship {
            if !ship.endpoint.starts_with("http://") && !ship.endpoint.starts_with("https://") {
                return Err(format!(
                    "ship.endpoint is {}, and it must be an http or https URL",
                    ship.endpoint
                ));
            }
            if ship.endpoint.starts_with("http://")
                && !ship.endpoint.starts_with("http://127.0.0.1")
                && !ship.endpoint.starts_with("http://localhost")
            {
                return Err(format!(
                    "ship.endpoint is {}, which sends receipts over plain HTTP to another \
                     machine. Use https, or 127.0.0.1 for a local test.",
                    ship.endpoint
                ));
            }
        }
        if self.tenant.id.is_empty() || self.tenant.epoch.is_empty() {
            return Err("tenant.id and tenant.epoch are both required".into());
        }
        if self.principal.kind != "system"
            && self.principal.kind != "human"
            && self.principal.kind != "scheduled"
        {
            return Err(format!(
                "principal.type is {}, and the format defines human, scheduled and system",
                self.principal.kind
            ));
        }
        Ok(())
    }

    pub fn fail_mode(&self) -> FailMode {
        self.recorder.fail_mode.expect("validated on load")
    }

    pub fn overflow(&self) -> Overflow {
        self.spool.overflow.expect("validated on load")
    }

    pub fn key_id(&self) -> String {
        format!("{}/{}", self.tenant.id, self.tenant.epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
schema = "recorder/v1"
[recorder]
shape = "tap"
fail_mode = "fail_open"
estate = "mcp-dev"
[tenant]
id = "ten_8f2c1a"
epoch = "2026-12"
private_key = "keys/tenant.private"
[spool]
path = "spool/receipts.jsonl"
overflow = "stop"
"#;

    #[test]
    fn a_minimal_file_loads_and_defaults_the_rest() {
        let c = Config::parse(MINIMAL).expect("valid");
        assert_eq!(c.fail_mode(), FailMode::FailOpen);
        assert_eq!(c.policy.mode, PolicyMode::Observed);
        assert_eq!(c.principal.kind, "system");
        assert_eq!(c.key_id(), "ten_8f2c1a/2026-12");
        assert_eq!(c.spool.max_bytes, 64 * 1024 * 1024);
    }

    #[test]
    fn no_fail_mode_is_refused_with_both_choices_named() {
        let text = MINIMAL.replace("fail_mode = \"fail_open\"\n", "");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("fail_open:"), "{err}");
        assert!(err.contains("fail_closed:"), "{err}");
    }

    #[test]
    fn no_overflow_policy_is_refused() {
        let text = MINIMAL.replace("overflow = \"stop\"\n", "");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("drop_oldest:"), "{err}");
    }

    #[test]
    fn enforced_mode_without_a_bundle_is_refused() {
        let text = format!("{MINIMAL}[policy]\nmode = \"enforced\"\n");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("implicit allow"), "{err}");
    }

    #[test]
    fn a_tap_that_claims_it_closes_is_refused() {
        // A tap cannot refuse an action, so it must not be configurable to say it did.
        let text = MINIMAL.replace("fail_mode = \"fail_open\"", "fail_mode = \"fail_closed\"");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("can never refuse an action"), "{err}");
    }

    #[test]
    fn an_unknown_field_is_refused_rather_than_ignored() {
        let text = MINIMAL.replace("shape = \"tap\"", "shape = \"tap\"\nfail_open = true");
        assert!(Config::parse(&text).is_err());
    }
}

#[cfg(test)]
mod ship_tests {
    use super::*;

    const WITH_SHIP: &str = r#"
schema = "recorder/v1"
[recorder]
shape = "tap"
fail_mode = "fail_open"
estate = "mcp-dev"
[tenant]
id = "ten_8f2c1a"
epoch = "2026-12"
private_key = "keys/tenant.private"
[spool]
path = "spool/receipts.jsonl"
overflow = "stop"
[ship]
endpoint = "PLACEHOLDER"
"#;

    fn with(endpoint: &str) -> Result<Config, String> {
        Config::parse(&WITH_SHIP.replace("PLACEHOLDER", endpoint))
    }

    #[test]
    fn shipping_is_optional_and_its_numbers_have_sensible_defaults() {
        let config = with("https://ingest.example.com/v1/receipts").expect("valid");
        let ship = config.ship.expect("present");
        assert_eq!(ship.batch_max_receipts, 100);
        assert_eq!(ship.backoff_max_ms, 60_000);
        assert!(ship.token_file.is_none());
    }

    #[test]
    fn plain_http_to_another_machine_is_refused_and_a_local_test_is_not() {
        assert!(with("http://ingest.example.com/v1/receipts").is_err());
        assert!(with("http://127.0.0.1:8787/v1/receipts").is_ok());
        assert!(with("ingest.example.com").is_err());
    }
}
