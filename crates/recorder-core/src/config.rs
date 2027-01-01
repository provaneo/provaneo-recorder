//! Configuration: one declarative file, validated on load, with no silent defaults for
//! the decisions that belong to the customer.
//!
//! The two fields with no default are `fail_mode` and the spool's `overflow`. Both
//! decide what happens to somebody else's traffic and somebody else's evidence, so the
//! recorder refuses to start rather than choose for them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    /// The facets this customer declares about their own arguments. Empty is the default
    /// and the common case: with none declared, no argument reaches a receipt in any
    /// form. See `crate::selectors`.
    #[serde(default, rename = "selector")]
    pub selectors: Vec<SelectorSection>,
    /// Absent means the recorder opens no port and sends nothing anywhere about itself.
    #[serde(default)]
    pub telemetry: Option<TelemetrySection>,
    /// Absent means nothing is anchored, and nothing at all leaves this machine. Present
    /// means a root and a sequence range are sent to the witness named here, and nothing
    /// else: see `AnchorSection`.
    #[serde(default)]
    pub anchor: Option<AnchorSection>,
    /// Absent means this installation cannot carry out a revocation. Present means it is
    /// the customer's own executor: it holds the estate credentials named here, fetches
    /// signed plans from the control plane and reports each step. The control plane never
    /// receives, stores or proxies any credential this section names.
    #[serde(default)]
    pub switch: Option<SwitchSection>,
}

/// The customer-side executor.
///
/// Everything that can change a customer's estate is in this section, on the customer's
/// own machine, and nothing in it is ever sent anywhere. A plan arrives signed and inert:
/// it names identifiers, and this file names the credentials. That split is the whole
/// reason the control plane can be trusted with the record.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwitchSection {
    /// Where plans are fetched and step results are reported.
    pub control_plane: String,
    /// A file holding the bearer token for the control plane. A file rather than a value,
    /// so a rotated token needs no edit and no restart.
    pub token_file: PathBuf,
    /// The trust root the executor checks a plan's signature against. Without it a plan
    /// is unverifiable, and an unverified plan is never run.
    pub trust_root: PathBuf,
    /// What this executor calls itself in a step result, so that an estate with two of
    /// them can be told apart.
    #[serde(default = "default_executor_id")]
    pub executor_id: String,
    /// How many times a step is attempted when an estate asks us to wait. One means no
    /// retry at all. Anything other than a wait is reported and the plan moves on.
    #[serde(default = "default_attempts")]
    pub max_attempts: u32,
    /// The longest this executor waits when an estate asks for longer.
    #[serde(default = "default_max_wait")]
    pub max_wait_ms: u64,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    /// How long `switch follow` waits before asking for work again, and the longest it
    /// waits after a run of empty answers. An off switch is idle nearly all the time, so
    /// the wait grows while nothing is waiting and drops back to the floor the moment
    /// something is: an incident is when a runner must not be mid-sleep.
    #[serde(default = "default_follow_floor")]
    pub follow_floor_ms: u64,
    #[serde(default = "default_follow_ceiling")]
    pub follow_ceiling_ms: u64,
    /// One entry per connected estate. An estate with no entry is a step this executor
    /// reports as having no credential, rather than one it quietly skips.
    #[serde(default, rename = "estate")]
    pub estates: BTreeMap<String, EstateSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EstateSection {
    /// The estate's own address, such as a gateway's switch interface.
    pub address: String,
    /// A file holding the credential for that estate. Never a value in this file, and
    /// never a value in the process list.
    pub token_file: PathBuf,
    /// Which instance of the estate this is, where a customer runs more than one.
    #[serde(default)]
    pub instance: Option<String>,
}

/// The `[switch]` block a runner needs, printed from the type that reads it.
///
/// Added 1 January 2027, for the console's executor key screen. Both surfaces had been
/// about to carry a hand-written copy of this block, and a copy of a configuration is the
/// fault this project keeps relearning: nine members, five of them added or defaulted
/// inside a week, and a note four days old was already short by five. The type is the only
/// thing that knows its own member names, so the skeleton is serialised FROM the type and a
/// test parses it back, which means a renamed member cannot leave a stale skeleton behind.
///
/// TWO HALVES, AND THEY MUST NOT BE PRINTED AS ONE. `control_plane`, every member name and
/// every default are ours. The paths, the estate addresses and the executor id belong to
/// whoever is configuring this, and a surface that fills them in is inventing the location
/// of somebody's credential files. Those arrive as placeholders in angle brackets, which no
/// loader accepts: the file fails to start rather than half starting, because unknown and
/// missing members are both refused.
pub struct Skeleton;

impl Skeleton {
    /// What a person pastes and fills in. The placeholders are deliberately not paths.
    pub fn toml() -> String {
        let section = SwitchSection {
            control_plane: "https://api.provaneo.com".into(),
            token_file: PathBuf::from("<path to your executor key file>"),
            trust_root: PathBuf::from("<path to your account's trust root file>"),
            executor_id: default_executor_id(),
            max_attempts: default_attempts(),
            max_wait_ms: default_max_wait(),
            timeout_ms: default_timeout(),
            follow_floor_ms: default_follow_floor(),
            follow_ceiling_ms: default_follow_ceiling(),
            estates: BTreeMap::from([(
                "<system name, such as mcp-gateway>".to_string(),
                EstateSection {
                    address: "<that system's own address>".into(),
                    token_file: PathBuf::from("<path to that system's credential file>"),
                    instance: None,
                },
            )]),
        };
        let body = toml::to_string_pretty(&section).unwrap_or_default();
        let mut out = String::from("[switch]\n");
        // executor_id is the one member here with a working default, so a placeholder in it
        // would be ACCEPTED: it would travel into every step result and sit in the record of
        // a real switch off reading like an instruction nobody carried out. Found by the
        // console thread reading this block before rendering it. Every other blank is a
        // path, an address or a system name, where leaving it unfilled is a refusal the
        // runner states. So this one is printed at its default and explained instead.
        for line in body.lines() {
            if let Some(rest) = line.strip_prefix("[estate.") {
                // One blank line before the estate's own heading, never two: the serialiser
                // leaves its own and a second reads as a missing section.
                while out.ends_with("\n\n") {
                    out.pop();
                }
                out.push_str(&format!("\n[switch.estate.{rest}\n"));
                continue;
            }
            if line == "[estate]" {
                continue;
            }
            if line.starts_with("executor_id = ") {
                out.push_str(
                    "# executor_id names this runner in its step results. The default below \
                     is fine\n# until one system has two runners, which is the only case that \
                     needs them told apart.\n",
                );
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// One sentence, published with the block so that both surfaces say it rather than
    /// each writing its own. A skeleton with gaps reads to some people as a page that has
    /// not finished loading.
    pub const NOTE: &'static str =
        "The values in angle brackets are yours to fill in. This block does not start a \
         runner as it stands.";

    /// The published form: the block, its digest, the sentence that belongs beside it, the
    /// member index and the version that printed it.
    ///
    /// THE STRING AND ITS DIGEST TRAVEL TOGETHER, at a named version, because the thing
    /// that publishes the site reads that repository and the network and nothing else: it
    /// cannot reach a shared folder or this machine, so a digest to check against something
    /// it cannot see is no check at all. Both are vendored in one commit. And a digest
    /// proves a copy is intact, never that a rendered block matches what we printed, which
    /// needs the string itself to compare against.
    pub fn document(version: &str) -> serde_json::Value {
        let toml = Self::toml();
        serde_json::json!({
            "version": version,
            "note": Self::NOTE,
            "toml": toml,
            "toml_sha256": sha256_hex(toml.as_bytes()),
            "parts": Self::parts(),
        })
    }

    /// The same thing in parts, for a surface that publishes it and wants to check that
    /// what it renders still contains each one.
    /// An INDEX OF THE MEMBERS, one entry per assignment, as a dotted key, so that a surface
    /// can line the two up and tell the two `token_file` members apart.
    ///
    /// NOT SOMETHING TO COMPARE A RENDERED BLOCK AGAINST, and it reads more machine-readable
    /// than it is: these dotted paths appear nowhere in the block itself, being identifiers
    /// rather than values, so a containment check of the kind that proved the shipping field
    /// cannot be pointed at this list at all. The only thing to compare a rendering against
    /// is `toml`, byte for byte. Said here because the list before it was a rough index and
    /// looked like one, where this one does not. The flat list it replaced
    /// named `token_file` once, carried a table heading as though it were a member, and left
    /// the estate's own credential out, so anything counting it against the block would not
    /// have matched. `instance` is in neither, being optional: an optional member shown as a
    /// blank reads as required, which is the fault this list is here to avoid.
    pub fn parts() -> Vec<&'static str> {
        vec![
            "switch.control_plane",
            "switch.token_file",
            "switch.trust_root",
            "switch.executor_id",
            "switch.max_attempts",
            "switch.max_wait_ms",
            "switch.timeout_ms",
            "switch.follow_floor_ms",
            "switch.follow_ceiling_ms",
            "switch.estate.<name>.address",
            "switch.estate.<name>.token_file",
        ]
    }
}

/// Hex sha256, for the digest published beside the block.
fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn default_executor_id() -> String {
    "executor".to_string()
}

fn default_attempts() -> u32 {
    3
}

fn default_max_wait() -> u64 {
    30_000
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
    /// The system the action lands in. The join key when actions are grouped by the
    /// system they landed in.
    pub estate: String,
    /// Who is answerable for this agent: a team, a person or a staff number, as this
    /// organisation names them. It is copied into every receipt this recorder writes and
    /// signed with it, and nothing anywhere checks it: it says who was declared
    /// responsible, never who approved an action or knew of it. Left out, no receipt
    /// carries an owner, which is itself a finding rather than a gap to fill in later.
    #[serde(default)]
    pub owner: Option<String>,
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
    /// Where the signing key lives. Absent is allowed, because checking a receipt needs
    /// no key at all and a configuration handed to somebody for checking should not have
    /// to name a private file they will never hold. Anything that signs asks for it
    /// through `signing_key`, which refuses by name rather than reading `None`.
    pub private_key: Option<PathBuf>,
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
    /// The public half of the key the bundle is signed with, as `keygen` writes it.
    /// Enforced mode without one is refused: rules that nobody signed are rules anyone
    /// who can write to the directory can change.
    #[serde(default)]
    pub public_key: Option<PathBuf>,
}

impl Default for PolicySection {
    fn default() -> Self {
        Self {
            mode: PolicyMode::Observed,
            bundle: None,
            public_key: None,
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
    /// Where to exchange that token for one scoped to this tenant and good for an hour.
    /// Unset, the token in the file is the token that is sent.
    #[serde(default)]
    pub token_endpoint: Option<String>,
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

fn default_follow_floor() -> u64 {
    5_000
}

fn default_follow_ceiling() -> u64 {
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

/// Where the customer watches the recorder itself, with the tools they already run.
///
/// Both halves are optional and both are off until set, because a component that opens a
/// port nobody asked for is the first thing a security review stops. Nothing here carries
/// anything about the traffic beyond what a receipt already carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetrySection {
    /// Where the counters are served, in the text format a Prometheus-compatible scraper
    /// reads. 9464 is the OpenTelemetry Prometheus exporter's own default port.
    #[serde(default)]
    pub metrics_addr: Option<String>,
    /// An OTLP collector's traces endpoint, which receives one span per recorded action.
    #[serde(default)]
    pub otlp_endpoint: Option<String>,
    /// A file holding the bearer token the collector issued, read before every request so
    /// that a rotated short-lived token needs no restart.
    #[serde(default)]
    pub otlp_token_file: Option<PathBuf>,
    /// How this recorder names itself to the collector.
    #[serde(default = "default_service_name")]
    pub service_name: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

fn default_service_name() -> String {
    "provaneo-recorder".to_string()
}

/// One declared facet, as written in the configuration file.
///
/// The parameters are separate optional fields rather than a shape per transform, so that
/// a `length` on a bucket is refused by name instead of producing a parse error that
/// names a line and not a mistake.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectorSection {
    /// The facet's name in the receipt.
    pub name: String,
    /// A dotted path into the call's arguments, such as `amount` or `account.region`.
    pub from: String,
    pub transform: TransformKind,
    /// `hash` only: a file holding at least 32 bytes of key material, held by the
    /// customer and never recorded.
    #[serde(default)]
    pub key_file: Option<PathBuf>,
    /// `prefix` only: how many characters to keep.
    #[serde(default)]
    pub length: Option<usize>,
    /// `bucket` only: the interval edges, ascending.
    #[serde(default)]
    pub buckets: Option<Vec<f64>>,
    /// `enumerate` only: the values that may be recorded as themselves.
    #[serde(default)]
    pub values: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransformKind {
    Hash,
    Prefix,
    Bucket,
    Enumerate,
}

impl fmt::Display for TransformKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            TransformKind::Hash => "hash",
            TransformKind::Prefix => "prefix",
            TransformKind::Bucket => "bucket",
            TransformKind::Enumerate => "enumerate",
        };
        f.write_str(name)
    }
}

/// Names a configuration receipt uses for the recorder's own settings. A facet may not
/// take one of them, or a reader could not tell a customer's facet from a setting.
/// The longest prefix a selector may keep. Past this a prefix stops being a facet and
/// starts being the value.
const MAX_PREFIX: usize = 16;

const RESERVED_FACETS: [&str; 8] = [
    "shape",
    "fail_mode",
    "overflow",
    "spool_max_bytes",
    "policy_mode",
    "upstream_argv_hash",
    "selectors_declared",
    "selectors_hash",
];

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
        if let Some(key) = self.tenant.private_key.as_mut() {
            beside(base, key);
        }
        beside(base, &mut self.spool.path);
        for path in [
            self.tenant.trust_root.as_mut(),
            self.policy.bundle.as_mut(),
            self.policy.public_key.as_mut(),
            self.ship.as_mut().and_then(|ship| ship.token_file.as_mut()),
        ]
        .into_iter()
        .flatten()
        {
            beside(base, path);
        }
        for selector in &mut self.selectors {
            if let Some(path) = selector.key_file.as_mut() {
                beside(base, path);
            }
        }
        if let Some(path) = self
            .telemetry
            .as_mut()
            .and_then(|telemetry| telemetry.otlp_token_file.as_mut())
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
        // Refused rather than trimmed away or escaped, on the same grounds as `--for`:
        // the value is copied verbatim into every receipt, where a blank or a control
        // character is unreadable and nobody would know which of the two it had been.
        if let Some(owner) = &self.recorder.owner {
            if owner.trim().is_empty() || owner.chars().any(char::is_control) {
                return Err(
                    "recorder.owner is set to an empty value or one carrying a control                      character. It is recorded verbatim in every receipt, so write who is                      answerable for this agent, or leave the key out and record nobody."
                        .into(),
                );
            }
        }
        if self.policy.mode == PolicyMode::Enforced && self.policy.bundle.is_none() {
            return Err(
                "policy.mode is enforced and no bundle is configured. Enforced mode with no \
                 bundle would mean an implicit allow, which this recorder does not have."
                    .into(),
            );
        }
        if self.policy.mode == PolicyMode::Enforced && self.policy.public_key.is_none() {
            return Err(
                "policy.mode is enforced and policy.public_key is not set. A bundle nobody \
                 signed is a bundle anyone who can write to its directory can change, and \
                 the digest in the receipts would follow them. Sign the bundle with \
                 `provaneo-recorder policy --bundle <dir> --sign-with <key>` and point \
                 policy.public_key at the public half of that key."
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
        // And the other way round: a shape that CAN refuse still only refuses when the
        // rules are being enforced. In observed mode a decision is recorded beside an
        // action that went ahead, so fail_closed there would be a setting that reads as
        // a guarantee and does nothing at all.
        if self.recorder.fail_mode == Some(FailMode::FailClosed)
            && self.recorder.shape != Shape::Tap
            && self.policy.mode != PolicyMode::Enforced
        {
            return Err(
                "fail_mode is fail_closed and policy.mode is observed. fail_closed means a \
                 call is refused when your rules cannot be evaluated, and nothing is refused \
                 in observed mode, so this setting would promise a stop that never happens. \
                 Set policy.mode to enforced with a bundle, or use fail_open."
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
            if let Some(endpoint) = &ship.token_endpoint {
                if ship.token_file.is_none() {
                    return Err(
                        "ship.token_endpoint is set and ship.token_file is not. The long-lived \
                         token in that file is what the recorder exchanges for a short-lived \
                         one, so there is nothing to ask with."
                            .into(),
                    );
                }
                // The same rule as the receipts endpoint, for the same reason, and more
                // sharply: this request carries the long-lived token.
                if !endpoint.starts_with("https://")
                    && !endpoint.starts_with("http://127.0.0.1")
                    && !endpoint.starts_with("http://localhost")
                {
                    return Err(format!(
                        "ship.token_endpoint is {endpoint}, which would send the long-lived \
                         token over plain HTTP to another machine. Use https, or 127.0.0.1 \
                         for a local test."
                    ));
                }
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
        self.validate_selectors()?;
        self.validate_telemetry()?;
        Ok(())
    }

    /// The two addresses, checked where they are written rather than where they are used.
    fn validate_telemetry(&self) -> Result<(), String> {
        let Some(telemetry) = &self.telemetry else {
            return Ok(());
        };
        if telemetry.metrics_addr.is_none() && telemetry.otlp_endpoint.is_none() {
            return Err(
                "a [telemetry] section is present and names neither metrics_addr nor \
                 otlp_endpoint, so it would do nothing. Set one, or remove the section."
                    .into(),
            );
        }
        if let Some(addr) = &telemetry.metrics_addr {
            if addr.parse::<std::net::SocketAddr>().is_err() {
                return Err(format!(
                    "telemetry.metrics_addr is {addr}, and it has to be an address and a port, \
                     such as 127.0.0.1:9464. Bind it to the loopback unless your scraper is on \
                     another machine."
                ));
            }
        }
        if let Some(endpoint) = &telemetry.otlp_endpoint {
            if !endpoint.starts_with("http://") && !endpoint.starts_with("https://") {
                return Err(format!(
                    "telemetry.otlp_endpoint is {endpoint}, and it must be an http or https URL, \
                     usually ending in /v1/traces."
                ));
            }
            if endpoint.starts_with("http://")
                && !endpoint.starts_with("http://127.0.0.1")
                && !endpoint.starts_with("http://localhost")
            {
                return Err(format!(
                    "telemetry.otlp_endpoint is {endpoint}, which sends spans over plain HTTP to \
                     another machine. Use https, or 127.0.0.1 for a collector running beside it."
                ));
            }
        }
        Ok(())
    }

    /// Every way a declared facet can be wrong, answered by name.
    ///
    /// A selector decides what of somebody's arguments reaches a signed record, so an
    /// entry that is nearly right is refused rather than interpreted. The alternative is
    /// a facet quietly missing from a month of receipts, discovered when somebody asks
    /// the question it was declared for.
    fn validate_selectors(&self) -> Result<(), String> {
        let mut seen: Vec<&str> = Vec::new();
        for selector in &self.selectors {
            let name = selector.name.as_str();
            if name.is_empty() {
                return Err(
                    "a selector has no name, and a facet has to be called something".into(),
                );
            }
            if !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            {
                return Err(format!(
                    "selector name {name} is not lower-case letters, digits and underscores. \
                     It is read by people as a column heading."
                ));
            }
            if RESERVED_FACETS.contains(&name) {
                return Err(format!(
                    "selector name {name} is one the recorder writes about its own settings, so \
                     a reader could not tell your facet from ours. Choose another name."
                ));
            }
            if seen.contains(&name) {
                return Err(format!(
                    "two selectors are both called {name}, and one would silently replace the \
                     other."
                ));
            }
            seen.push(name);

            if selector.from.is_empty() || selector.from.split('.').any(str::is_empty) {
                return Err(format!(
                    "selector {name} reads from `{}`, which is not a path into the arguments. \
                     Write `amount`, or `account.region` for a nested field.",
                    selector.from
                ));
            }

            let wrong = |parameter: &str| {
                Err(format!(
                    "selector {name} is a {} and carries {parameter}, which belongs to another \
                     transform.",
                    selector.transform
                ))
            };
            match selector.transform {
                TransformKind::Hash => {
                    if selector.key_file.is_none() {
                        return Err(format!(
                            "selector {name} hashes and names no key_file. A bare digest of a \
                             short value, an account number or an address, is guessed back in \
                             seconds, so the hash is taken under a key you hold. 32 bytes or more."
                        ));
                    }
                    if selector.length.is_some() {
                        return wrong("length");
                    }
                    if selector.buckets.is_some() {
                        return wrong("buckets");
                    }
                    if selector.values.is_some() {
                        return wrong("values");
                    }
                }
                TransformKind::Prefix => {
                    match selector.length {
                        None => {
                            return Err(format!(
                                "selector {name} takes a prefix and does not say how long. A \
                                 prefix is part of the value, so the length is yours to choose: \
                                 1 to {MAX_PREFIX}."
                            ))
                        }
                        Some(length) if length == 0 || length > MAX_PREFIX => {
                            return Err(format!(
                                "selector {name} keeps {length} characters, and the range is 1 to \
                                 {MAX_PREFIX}. Beyond that a prefix is the value with a haircut."
                            ))
                        }
                        Some(_) => {}
                    }
                    if selector.key_file.is_some() {
                        return wrong("key_file");
                    }
                    if selector.buckets.is_some() {
                        return wrong("buckets");
                    }
                    if selector.values.is_some() {
                        return wrong("values");
                    }
                }
                TransformKind::Bucket => {
                    match &selector.buckets {
                        None => {
                            return Err(format!(
                                "selector {name} buckets and names no edges. Write \
                                 buckets = [100, 1000] for under a hundred, a hundred to a \
                                 thousand, and a thousand or more."
                            ))
                        }
                        Some(edges) => {
                            if edges.is_empty() {
                                return Err(format!(
                                    "selector {name} has an empty list of bucket edges, which is \
                                     one bucket holding everything."
                                ));
                            }
                            if edges.iter().any(|edge| !edge.is_finite()) {
                                return Err(format!(
                                    "selector {name} has a bucket edge that is not a finite \
                                     number."
                                ));
                            }
                            if edges.windows(2).any(|pair| pair[1] <= pair[0]) {
                                return Err(format!(
                                    "selector {name} has bucket edges that do not ascend. Sorted \
                                     and without repeats, or the labels would overlap."
                                ));
                            }
                        }
                    }
                    if selector.key_file.is_some() {
                        return wrong("key_file");
                    }
                    if selector.length.is_some() {
                        return wrong("length");
                    }
                    if selector.values.is_some() {
                        return wrong("values");
                    }
                }
                TransformKind::Enumerate => {
                    match &selector.values {
                        None => {
                            return Err(format!(
                                "selector {name} enumerates and lists no values. Everything would \
                                 be recorded as `other`."
                            ))
                        }
                        Some(values) => {
                            if values.is_empty() {
                                return Err(format!(
                                    "selector {name} has an empty list of values, so everything \
                                     would be recorded as `other`."
                                ));
                            }
                            if values.iter().any(String::is_empty) {
                                return Err(format!("selector {name} lists an empty value."));
                            }
                            if values.contains(&"other".to_string()) {
                                return Err(format!(
                                    "selector {name} lists `other`, which is what this transform \
                                     records for a value that is not on the list. A reader could \
                                     not tell the two apart."
                                ));
                            }
                        }
                    }
                    if selector.key_file.is_some() {
                        return wrong("key_file");
                    }
                    if selector.length.is_some() {
                        return wrong("length");
                    }
                    if selector.buckets.is_some() {
                        return wrong("buckets");
                    }
                }
            }
        }
        Ok(())
    }

    /// The declared facets, with any key material read in.
    ///
    /// Separate from validation because it touches the disk: a configuration is checked
    /// wherever it is written, and the keys are read where the recorder runs.
    pub fn selectors(&self) -> Result<Vec<crate::selectors::Selector>, String> {
        use crate::selectors::{Selector, Transform};
        self.selectors
            .iter()
            .map(|declared| {
                let transform = match declared.transform {
                    TransformKind::Hash => {
                        let path = declared.key_file.as_ref().expect("validated on load");
                        let key = std::fs::read(path).map_err(|e| {
                            format!("selector {}: {}: {e}", declared.name, path.display())
                        })?;
                        // One trailing line ending is removed, because that is what a text
                        // editor adds and a reader never sees. A key that changes when
                        // somebody opens the file is worse than no key at all.
                        let mut key = key.as_slice();
                        if let Some(trimmed) = key.strip_suffix(b"\n") {
                            key = trimmed;
                        }
                        if let Some(trimmed) = key.strip_suffix(b"\r") {
                            key = trimmed;
                        }
                        let key = key.to_vec();
                        if key.len() < 32 {
                            return Err(format!(
                                "selector {}: {} holds {} bytes of key. 32 or more, because this \
                                 key is the only thing standing between a facet and the value it \
                                 was made from.",
                                declared.name,
                                path.display(),
                                key.len()
                            ));
                        }
                        Transform::Hash { key }
                    }
                    TransformKind::Prefix => Transform::Prefix {
                        length: declared.length.expect("validated on load"),
                    },
                    TransformKind::Bucket => Transform::Bucket {
                        edges: declared.buckets.clone().expect("validated on load"),
                    },
                    TransformKind::Enumerate => Transform::Enumerate {
                        values: declared.values.clone().expect("validated on load"),
                    },
                };
                Ok(Selector {
                    name: declared.name.clone(),
                    from: declared.from.clone(),
                    transform,
                })
            })
            .collect()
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

    /// The signing key, for the one thing that needs it. Recording signs; checking does
    /// not, so this refuses here with a sentence naming the field rather than letting a
    /// missing key surface as an unreadable path somewhere further in.
    pub fn signing_key(&self) -> Result<&std::path::Path, String> {
        match self.tenant.private_key.as_deref() {
            Some(path) => Ok(path),
            None => Err(format!(
                "this configuration names no signing key, so it cannot write receipts. \
                 Add `private_key` to [tenant] naming the key for {}, or run `init` to \
                 make one. Checking receipts needs no key and works without it.",
                self.key_id()
            )),
        }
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

    /// MINIMAL plus the selector entries given, so that every case below differs from a
    /// working file by exactly the thing it is testing.
    fn with(selectors: &str) -> String {
        format!("{MINIMAL}{selectors}")
    }

    #[test]
    fn a_file_that_declares_nothing_declares_no_facets() {
        let c = Config::parse(MINIMAL).expect("valid");
        assert!(
            c.selectors.is_empty(),
            "no facet is recorded unless the customer declares it"
        );
        assert!(c.selectors().expect("no keys to read").is_empty());
    }

    #[test]
    fn the_four_transforms_load() {
        let c = Config::parse(&with(
            r#"
[[selector]]
name = "size"
from = "amount"
transform = "bucket"
buckets = [100, 1000]
[[selector]]
name = "region"
from = "account.region"
transform = "enumerate"
values = ["eu", "us"]
[[selector]]
name = "folder"
from = "path"
transform = "prefix"
length = 4
[[selector]]
name = "account"
from = "account_id"
transform = "hash"
key_file = "keys/facets.key"
"#,
        ))
        .expect("valid");
        assert_eq!(c.selectors.len(), 4);
        assert_eq!(c.selectors[0].transform, TransformKind::Bucket);
        assert_eq!(c.selectors[3].transform, TransformKind::Hash);
    }

    /// Every refusal, by the message somebody would be looking at. Each asserts a word
    /// from the explanation, not the whole sentence, so a reworded message does not fail
    /// the test and a message that stops explaining itself does.
    #[test]
    fn a_declaration_that_is_nearly_right_is_refused() {
        let cases: [(&str, &str); 12] = [
            (
                r#"
[[selector]]
name = "Size"
from = "amount"
transform = "bucket"
buckets = [100]
"#,
                "lower-case",
            ),
            (
                r#"
[[selector]]
name = "policy_mode"
from = "amount"
transform = "bucket"
buckets = [100]
"#,
                "own settings",
            ),
            (
                r#"
[[selector]]
name = "size"
from = "amount"
transform = "bucket"
buckets = [100]
[[selector]]
name = "size"
from = "total"
transform = "bucket"
buckets = [100]
"#,
                "both called size",
            ),
            (
                r#"
[[selector]]
name = "size"
from = "account..region"
transform = "bucket"
buckets = [100]
"#,
                "not a path",
            ),
            (
                r#"
[[selector]]
name = "account"
from = "account_id"
transform = "hash"
"#,
                "guessed back",
            ),
            (
                r#"
[[selector]]
name = "account"
from = "account_id"
transform = "hash"
key_file = "keys/facets.key"
length = 4
"#,
                "belongs to another transform",
            ),
            (
                r#"
[[selector]]
name = "folder"
from = "path"
transform = "prefix"
"#,
                "how long",
            ),
            (
                r#"
[[selector]]
name = "folder"
from = "path"
transform = "prefix"
length = 64
"#,
                "haircut",
            ),
            (
                r#"
[[selector]]
name = "size"
from = "amount"
transform = "bucket"
"#,
                "no edges",
            ),
            (
                r#"
[[selector]]
name = "size"
from = "amount"
transform = "bucket"
buckets = [1000, 100]
"#,
                "ascend",
            ),
            (
                r#"
[[selector]]
name = "region"
from = "region"
transform = "enumerate"
"#,
                "lists no values",
            ),
            (
                r#"
[[selector]]
name = "region"
from = "region"
transform = "enumerate"
values = ["eu", "other"]
"#,
                "tell the two apart",
            ),
        ];
        for (selector, expected) in cases {
            let error = Config::parse(&with(selector))
                .expect_err(&format!("this should be refused: {selector}"));
            assert!(
                error.contains(expected),
                "the refusal should explain itself and say `{expected}`, and it said: {error}"
            );
        }
    }

    #[test]
    fn a_transform_nobody_implemented_is_refused_by_name() {
        let error = Config::parse(&with(
            r#"
[[selector]]
name = "size"
from = "amount"
transform = "round_to_the_nearest_thousand"
"#,
        ))
        .expect_err("refused");
        assert!(
            error.contains("round_to_the_nearest_thousand"),
            "the error should name what was written: {error}"
        );
    }

    #[test]
    fn a_short_key_is_refused_rather_than_stretched() {
        let dir =
            std::env::temp_dir().join(format!("provaneo-selector-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let key = dir.join("short.key");
        std::fs::write(&key, b"too short\n").expect("write");
        let text = with(&format!(
            r#"
[[selector]]
name = "account"
from = "account_id"
transform = "hash"
key_file = "{}"
"#,
            key.display().to_string().replace('\\', "/")
        ));
        let config = Config::parse(&text).expect("the file itself is valid");
        let error = config.selectors().expect_err("the key is too short");
        assert!(error.contains("32 or more"), "{error}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn telemetry_is_off_until_an_address_is_set() {
        let c = Config::parse(MINIMAL).expect("valid");
        assert!(
            c.telemetry.is_none(),
            "no port is opened unless the operator asks for one"
        );
    }

    #[test]
    fn a_telemetry_section_that_would_do_nothing_is_refused() {
        let error = Config::parse(&with("\n[telemetry]\n")).expect_err("refused");
        assert!(error.contains("would do nothing"), "{error}");
    }

    #[test]
    fn a_telemetry_address_is_checked_where_it_is_written() {
        let cases = [
            ("metrics_addr = \"9464\"", "address and a port"),
            ("otlp_endpoint = \"collector:4318\"", "http or https"),
            (
                "otlp_endpoint = \"http://collector.example.com/v1/traces\"",
                "plain HTTP to another machine",
            ),
        ];
        for (line, expected) in cases {
            let error =
                Config::parse(&with(&format!("\n[telemetry]\n{line}\n"))).expect_err("refused");
            assert!(error.contains(expected), "{line} gave: {error}");
        }
        // And the two that are right are accepted, or the test above proves nothing.
        let c = Config::parse(&with(
            "\n[telemetry]\nmetrics_addr = \"127.0.0.1:9464\"\n\
             otlp_endpoint = \"http://127.0.0.1:4318/v1/traces\"\n",
        ))
        .expect("valid");
        let telemetry = c.telemetry.expect("present");
        assert_eq!(telemetry.service_name, "provaneo-recorder");
    }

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
    fn an_owner_is_optional_and_recorded_as_written() {
        let c = Config::parse(MINIMAL).expect("valid");
        assert!(c.recorder.owner.is_none(), "no owner is the default");
        let text = MINIMAL.replace(
            "estate = \"mcp-dev\"",
            "estate = \"mcp-dev\"\nowner = \"platform-team\"",
        );
        let c = Config::parse(&text).expect("valid");
        assert_eq!(c.recorder.owner.as_deref(), Some("platform-team"));
    }

    #[test]
    fn an_empty_or_unreadable_owner_is_refused_rather_than_recorded() {
        // It goes verbatim into every receipt, where a blank and a control character are
        // indistinguishable from each other and from a bug.
        for value in ["", "   ", "platform\tteam"] {
            let text = MINIMAL.replace(
                "estate = \"mcp-dev\"",
                &format!("estate = \"mcp-dev\"\nowner = \"{value}\""),
            );
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains("recorder.owner"), "{value:?}: {err}");
        }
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

#[cfg(test)]
mod skeleton_tests {
    use super::*;

    /// The point of printing the block from the type: a member renamed in the struct cannot
    /// leave a skeleton behind that names the old one, because this parses the skeleton
    /// back through the same loader, and the loader refuses an unknown member.
    #[test]
    fn the_skeleton_parses_back_through_the_loader_that_reads_it() {
        #[derive(Deserialize)]
        struct Whole {
            switch: SwitchSection,
        }
        let text = Skeleton::toml();
        let section = toml::from_str::<Whole>(&text)
            .expect("the skeleton must parse as a [switch] block")
            .switch;
        assert_eq!(section.control_plane, "https://api.provaneo.com");
        assert_eq!(section.follow_floor_ms, 5_000);
        assert_eq!(section.follow_ceiling_ms, 60_000);
        assert_eq!(section.estates.len(), 1, "one estate, shown as an example");
        let assignments: Vec<&str> = text
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| line.split_once(" = ").map(|(key, _)| key))
            .collect();
        let parts = Skeleton::parts();
        assert_eq!(
            parts.len(),
            assignments.len(),
            "one part per assignment, or anything lining the two up is wrong before it starts"
        );
        for part in &parts {
            let leaf = part.rsplit('.').next().expect("a dotted key has a leaf");
            assert!(
                assignments.contains(&leaf),
                "parts names {part} and the block has no {leaf}"
            );
        }
        assert_eq!(
            parts.iter().filter(|p| p.ends_with("token_file")).count(),
            2,
            "both token_file members are named, since the executor key and an estate \
             credential are the distinction a reader most needs"
        );
    }

    /// Nothing in it that belongs to the person configuring it is filled in. A path here
    /// would be this build guessing where somebody keeps a credential, and a guess that
    /// happens to be a valid path is worse than one that is not.
    #[test]
    fn nothing_of_theirs_is_filled_in_and_it_does_not_start_as_it_stands() {
        let text = Skeleton::toml();
        for placeholder in [
            "<path to your executor key file>",
            "<path to your account's trust root file>",
            "<that system's own address>",
        ] {
            assert!(text.contains(placeholder), "missing {placeholder}");
        }
        #[derive(Deserialize)]
        struct Whole {
            switch: SwitchSection,
        }
        let parsed = toml::from_str::<Whole>(&text).expect("parses").switch;
        assert!(
            parsed.token_file.to_string_lossy().starts_with('<'),
            "a placeholder must stay a placeholder"
        );
    }

    /// The digest published beside the block is a digest OF THAT BLOCK, checked here rather
    /// than trusted, because the one thing a published digest must never be is a digest of
    /// something else.
    #[test]
    fn the_published_digest_is_the_digest_of_the_published_string() {
        let document = Skeleton::document("test");
        let toml = document["toml"].as_str().expect("a string");
        let digest = document["toml_sha256"].as_str().expect("a digest");
        assert_eq!(digest, &sha256_hex(toml.as_bytes()));
        assert_eq!(digest.len(), 64);
        assert_eq!(toml, &Skeleton::toml());
    }

    /// The placeholder form itself, agreed with the thread that publishes this on 1 January
    /// 2027: angle brackets and lower case throughout. Their build refuses a capitalised
    /// placeholder token, so a bracketed capitalised path would pass their checks one week
    /// and fail them the next by a single character. Asserted here rather than remembered.
    #[test]
    fn every_placeholder_is_angle_bracketed_and_lower_case() {
        for line in Skeleton::toml().lines() {
            let Some((_, value)) = line.split_once(" = ") else {
                continue;
            };
            let value = value.trim_matches('"');
            if !value.starts_with('<') {
                continue;
            }
            assert!(
                value.ends_with('>'),
                "{line}: a placeholder must close its bracket"
            );
            assert!(
                value.chars().all(|c| !c.is_ascii_uppercase()),
                "{line}: placeholders are lower case, because a capital fails the build that \
                 publishes them"
            );
        }
        for heading in Skeleton::toml().lines().filter(|l| l.starts_with('[')) {
            assert!(
                heading.chars().all(|c| !c.is_ascii_uppercase()),
                "{heading}: the estate placeholder in a heading is lower case too"
            );
        }
    }
}
