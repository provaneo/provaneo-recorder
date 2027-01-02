//! `provaneo-recorder` writes a signed receipt for every action an agent takes.
//!
//! The tap shape is here first because it is the one a platform team will run without a
//! meeting: the recorder sits between an MCP client and an MCP server, passes every byte
//! through unchanged, and writes down what it saw. If the recorder dies, the traffic
//! does not: the proxy is a copy, not a decision.

#[cfg(feature = "switch")]
mod switch;

use clap::{Parser, Subcommand};
use recorder_core::adapters::mcp;
use recorder_core::capture::{Deployment, Entry};
use recorder_core::chain::{Chain, Recorded};
use recorder_core::config::{Config, FailMode, Overflow, Shape};
use recorder_core::record::Decision;
use recorder_core::record::{hash_of, Observed};
use recorder_core::spool::Wrote;
use recorder_core::{sign, time, ulid};
use recorder_gateway::Observation;
use recorder_policy::bundle::Bundle;
use recorder_policy::Engine;
use recorder_ship::transport::Http;
use recorder_ship::{Settings, Shipper};
use recorder_telemetry::spans::{Span, Traces};
use recorder_telemetry::Metrics;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command as Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;

mod plain;
mod report;
mod session;
use session::Session;

#[derive(Parser)]
#[command(
    name = "provaneo-recorder",
    about = "Record every action an agent takes as a signed receipt.",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load the configuration, state what it chose, and exit.
    Validate {
        #[arg(long)]
        config: PathBuf,
    },
    /// Record an MCP session by sitting between the client and the server.
    Tap {
        #[arg(long)]
        config: PathBuf,
        /// Print the receipts that would be written and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Say nothing for each receipt. A long-running tap should use this: the summary,
        /// the warnings and anything dropped are still printed.
        #[arg(long)]
        quiet: bool,
        /// The MCP server to run, after `--`.
        #[arg(last = true, required = true)]
        upstream: Vec<String>,
    },
    /// Record live traffic over HTTP by standing in its path.
    ///
    /// Two things reach a system over HTTP rather than through a pipe: one agent handing
    /// work to another, and an app calling a tool at a web address. Neither has a pipe to
    /// sit inside, so to see them as they happen the recorder has to be the address the
    /// caller sends to. It forwards every byte of a call it allows, including a streamed
    /// answer frame by frame, and writes a signed receipt for each handover and each tool
    /// call that goes through it. Which of the two a request is, it reads from the
    /// request. Unlike the tap, a gateway can refuse a call, which is the whole reason
    /// enforced policy and `fail_closed` mean anything in this shape.
    Gateway {
        #[arg(long)]
        config: PathBuf,
        /// Where to listen. This is the address the calling agent is pointed at.
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: String,
        /// The agent or tool server being called, as a URL. A path here is used as a
        /// prefix in front of the caller's own path.
        #[arg(long)]
        upstream: String,
        /// The request header that names who a call is made for, such as
        /// `X-Provaneo-Principal`. Without it, every receipt of this run carries the
        /// principal from the configuration file. Either way the name is declared and
        /// not checked: neither protocol carries a human identity.
        #[arg(long)]
        principal_header: Option<String>,
        /// The request header that names the caller, for a gateway in front of several
        /// of them. An MCP client names itself in the call, so this fills a gap rather
        /// than replacing what was observed.
        #[arg(long)]
        caller_header: Option<String>,
        /// The caller's name, where there is only one.
        #[arg(long)]
        caller_name: Option<String>,
        /// How much of a request body is read in order to record it. Your rules cannot
        /// be evaluated for a body above this, so the fail mode decides whether it is
        /// refused or forwarded, and either way it is recorded as a call the gateway
        /// could not read.
        #[arg(long, default_value_t = 16 * 1024 * 1024)]
        max_body_bytes: usize,
        /// How long to wait for the called agent.
        #[arg(long, default_value_t = 30_000)]
        timeout_ms: u64,
        /// How often to fetch the called agent's card again. 0 fetches it once. A tool
        /// server has no card and none is looked for after the first answer.
        #[arg(long, default_value_t = 300)]
        card_refresh_secs: u64,
        /// Where the switch interface listens, such as `127.0.0.1:8099`. This is the
        /// address your revocation executor is pointed at, and it must not be reachable
        /// by the agents this gateway forwards for. Unset, this gateway records and
        /// enforces your rules but cannot be switched off from the outside.
        // Behind the `switch` feature, like the `switch` subcommand and for the same
        // reason: no published download carries a way to switch an agent off. Gated
        // with arg(skip) rather than cfg, so the field exists in both builds and the
        // destructure below, GatewayArgs and switch_interface compile unchanged. A
        // skipped argument is not parsed and not listed in --help, and takes its
        // Default, which for Option is None, so switch_interface returns Ok(None) and
        // no interface can start in a default build.
        #[cfg_attr(not(feature = "switch"), arg(skip))]
        #[cfg_attr(feature = "switch", arg(long))]
        switch_listen: Option<String>,
        /// A file holding the token the switch interface requires. A file rather than an
        /// argument, so the token is not in the process list.
        // Behind the `switch` feature; see switch_listen above.
        #[cfg_attr(not(feature = "switch"), arg(skip))]
        #[cfg_attr(feature = "switch", arg(long))]
        switch_token_file: Option<PathBuf>,
        /// Where the list of switched-off agents is kept. It is written before the
        /// switch answers, so a gateway that restarts comes back still refusing them.
        /// Defaults to `revocations.json` beside the spool.
        // Behind the `switch` feature; see switch_listen above.
        #[cfg_attr(not(feature = "switch"), arg(skip))]
        #[cfg_attr(feature = "switch", arg(long))]
        switch_list: Option<PathBuf>,
        /// Print the receipts that would be written and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Say nothing for each receipt. A long-running gateway should use this.
        #[arg(long)]
        quiet: bool,
    },
    /// Withdraw an agent's access across the systems you have connected, or put it back.
    ///
    /// Needs a `[switch]` section in your configuration: the control plane, the trust
    /// root a plan is checked against, and one estate per connected system with the
    /// credential that system needs. Those credentials stay on this machine.
    ///
    /// BEHIND A FEATURE THAT IS OFF BY DEFAULT, so that a plain `cargo build --release`
    /// and every published archive and package leave this verb out. Compiling a plan is
    /// not something this download can do on its own, and the README says so; a build
    /// flag is the only way to keep that sentence true without remembering to at tag
    /// time. Turn it on with `--features switch`.
    #[cfg(feature = "switch")]
    Switch {
        #[command(subcommand)]
        what: SwitchCommand,
    },
    /// Record a captured session: traffic another tool observed, one exchange a line.
    Replay {
        #[arg(long)]
        config: PathBuf,
        /// The capture file: JSON lines, a JSON array, or a single entry.
        capture: PathBuf,
        /// Print the receipts that would be written and write nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Have a witness countersign the receipts written so far, so that a later change to
    /// them shows.
    ///
    /// Every other check the recorder can offer is a question about the tenant's own
    /// signing key, and the holder of that key can rewrite the spool and sign it again.
    /// This sends a hash of a batch of receipts, and where the batch sits in the
    /// sequence, to a witness that keeps its own key and will not sign a second, different
    /// history for a range it has already covered. Nothing else leaves: no receipt, no
    /// tool name, no argument, nobody's name.
    Anchor {
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// Print exactly what would be sent, and send nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Move spooled receipts to the ingest endpoint the configuration names.
    Ship {
        #[arg(long)]
        config: PathBuf,
        /// Keep shipping at the configured interval instead of making one pass.
        #[arg(long)]
        follow: bool,
    },
    /// Check a policy bundle, and print the decision it gives for each captured action.
    ///
    /// Made to run in the customer's own continuous integration, so that a change to
    /// their rules is reviewed like a change to their code.
    Policy {
        #[arg(long)]
        bundle: PathBuf,
        /// A capture file of actions to decide. Omit to check the bundle alone.
        #[arg(long)]
        fixtures: Option<PathBuf>,
        /// The estate to assume for captured actions that do not name one.
        #[arg(long, default_value = "unknown")]
        estate: String,
        /// Decide every captured action this many times and report the latency spread.
        #[arg(long)]
        bench: Option<u32>,
        /// Sign the bundle with this private key instead of deciding anything. Writes
        /// `bundle.sig` beside it, which a recorder with `policy.public_key` set then
        /// checks before it uses the rules.
        #[arg(long)]
        sign_with: Option<PathBuf>,
        /// The name the signature carries, so a reader can tell which key signed it.
        #[arg(long, default_value = "policy")]
        key_id: String,
    },
    /// Make a P-256 tenant key pair.
    Keygen {
        #[arg(long, default_value = "keys/tenant")]
        out: PathBuf,
    },
    /// Set a folder up to record: a key, a trust root and a configuration, in one step.
    Init {
        /// Where to write. The folder is created if it is not there.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Your identifier for the estate being recorded, such as `payments-prod`.
        #[arg(long, default_value = "my-estate")]
        estate: String,
        /// Your tenant identifier. It appears in every receipt and in the key id.
        #[arg(long, default_value = "my-tenant")]
        tenant: String,
        /// Where the recorder sits. `tap` forwards an MCP server's bytes untouched and
        /// can never refuse a call. `gateway` is the address agents send to, and `sidecar`
        /// is the same thing in front of a single agent; both can refuse a call, which is
        /// what makes `--fail-mode closed` mean anything.
        #[arg(long, default_value = "tap")]
        shape: String,
        /// What happens when policy cannot be evaluated at all: `open` lets the action
        /// through and says so in the receipt, `closed` refuses it and says so.
        #[arg(long)]
        fail_mode: Option<String>,
        /// What happens when the spool is full: `keep-oldest` loses new receipts,
        /// `keep-newest` loses old ones, `stop` records nothing further.
        #[arg(long)]
        when_full: Option<String>,
        /// Who the agent is acting for: a username, an employee number, whatever your own
        /// systems call them. Left out, every receipt says `system`, meaning nobody was
        /// named. This is what you declare, not an identity the recorder checked.
        #[arg(long = "for")]
        principal: Option<String>,
        /// Overwrite files that are already there.
        #[arg(long)]
        force: bool,
    },
    /// Check a receipt the way anybody else would: the published reader's own checks.
    Verify {
        /// The configuration, used to find the spool and the trust root.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// A single receipt. Without this, the newest receipt in the spool is checked.
        receipt: Option<PathBuf>,
        /// The trust root to check the signature against, when you are checking a receipt
        /// somebody sent you and have no configuration of theirs.
        #[arg(long)]
        trust_root: Option<PathBuf>,
        /// The checkpoint the receipt's anchor names, so that inclusion can be proved
        /// rather than only recomputed. The output asks for this file by name.
        #[arg(long)]
        checkpoint: Option<PathBuf>,
        /// A chain segment covering this receipt, in place of the spool: a JSON array, or
        /// one receipt a line, as the spool itself is written.
        #[arg(long)]
        chain: Option<PathBuf>,
    },
    /// The same receipt and the same checks, written out in plain words.
    Read {
        /// The configuration, used to find the spool and the trust root.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// A single receipt. Without this, the newest receipt in the spool is read.
        receipt: Option<PathBuf>,
        /// The trust root to check the signature against, when you are reading a receipt
        /// somebody sent you and have no configuration of theirs.
        #[arg(long)]
        trust_root: Option<PathBuf>,
        /// The checkpoint the receipt's anchor names, so that inclusion can be proved
        /// rather than only recomputed.
        #[arg(long)]
        checkpoint: Option<PathBuf>,
        /// A chain segment covering this receipt, in place of the spool: a JSON array, or
        /// one receipt a line.
        #[arg(long)]
        chain: Option<PathBuf>,
    },
    /// Write a trust-root/v1 document naming a key made by keygen, so that a reader
    /// checking your receipts knows which key signed them and when it was valid.
    TrustRoot {
        /// The public half of the key, as keygen wrote it.
        #[arg(long)]
        public_key: PathBuf,
        /// The name the key is known by in every receipt it signs, `<tenant>/<epoch>`.
        #[arg(long)]
        key_id: String,
        /// When this key starts being valid, as a UTC time ending in Z. A receipt signed
        /// outside its key's window fails the check rather than being trusted.
        #[arg(long)]
        not_before: String,
        /// When it stops, written the same way. The window is half open: a receipt at
        /// this exact moment is outside it.
        #[arg(long)]
        not_after: String,
        #[arg(long, default_value = "trust-root.json")]
        out: PathBuf,
    },
}

/// A receipt that fails a check is not an error in the tool, so it exits 1, the same as
/// the published reader. Exit 2 is kept for a tool that could not do its job at all.
const CHECK_FAILED: &str = "the receipt did not pass every check";

/// A witness that refuses a batch has answered the question it was asked, so this is a
/// finding and exits 1 beside the other findings. Exit 2 stays for a tool that could not
/// do its job: an unreachable witness, an unreadable spool, a missing token.
const WITNESS_REFUSED: &str = "the witness did not countersign this batch";

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("provaneo-recorder: {message}");
            if message == CHECK_FAILED || message == WITNESS_REFUSED {
                std::process::ExitCode::from(1)
            } else {
                std::process::ExitCode::from(2)
            }
        }
    }
}

fn run() -> Result<(), String> {
    match Cli::parse().command {
        Command::Validate { config } => {
            let config_path = config;
            let config = Config::load(&config_path)?;
            // Everything a start would read is read here too. A `validate` that says a
            // configuration is valid and a recorder that then refuses to start with it
            // are a worse pair than no `validate` at all.
            readable(&config_path, &config)?;
            println!("configuration is valid.");
            println!("  shape        {:?}", config.recorder.shape);
            println!(
                "  fail mode    {}",
                match config.fail_mode() {
                    FailMode::FailOpen =>
                        "fail_open: policy that cannot be evaluated does not stop the action",
                    FailMode::FailClosed =>
                        "fail_closed: policy that cannot be evaluated stops the action",
                }
            );
            println!(
                "  overflow     {}",
                match config.overflow() {
                    Overflow::DropOldest =>
                        "drop_oldest: the oldest unshipped receipts are lost first",
                    Overflow::DropNewest =>
                        "drop_newest: new receipts are lost and the history is kept",
                    Overflow::Stop =>
                        "stop: recording stops, and in a mediating shape so does traffic",
                }
            );
            println!("  key          {}", config.key_id());
            println!("  spool        {}", config.spool.path.display());
            println!("  estate       {}", config.recorder.estate);
            // Said either way. Whether anything leaves this machine is the decision an
            // operator is most likely to be asked about, so it is not left to be inferred
            // from the absence of a line.
            match (&config.ship, &config.anchor) {
                (None, None) => {
                    println!("  leaves       nothing. Receipts stay here, and nothing is anchored")
                }
                (Some(ship), None) => println!("  leaves       receipts, to {}", ship.endpoint),
                (None, Some(anchor)) => println!(
                    "  leaves       a hash of each batch, to {} as log {}",
                    anchor.witness, anchor.log
                ),
                (Some(ship), Some(anchor)) => {
                    println!("  leaves       receipts, to {}", ship.endpoint);
                    println!(
                        "               a hash of each batch, to {} as log {}",
                        anchor.witness, anchor.log
                    );
                }
            }
            // Said either way, for the same reason: an open port is a thing a security
            // review asks about, and so is the absence of one.
            match &config.telemetry {
                None => println!("  watching     no port is opened and nothing is sent"),
                Some(telemetry) => {
                    match &telemetry.metrics_addr {
                        Some(addr) => println!("  watching     counters at http://{addr}/metrics"),
                        None => println!("  watching     no counters are served"),
                    }
                    if let Some(endpoint) = &telemetry.otlp_endpoint {
                        println!("               one span per action, to {endpoint}");
                    }
                }
            }
            let declared = declared_facets(&config);
            match declared.as_array().map(Vec::as_slice) {
                Some([]) | None => {
                    println!("  facets       none. No argument reaches a receipt in any form")
                }
                Some(facets) => println!(
                    "  facets       {}",
                    facets
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
            Ok(())
        }
        Command::Keygen { out } => {
            let (private, public) = sign::keygen()?;
            if let Some(dir) = out.parent() {
                if !dir.as_os_str().is_empty() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
            }
            let private_path = out.with_extension("private");
            let public_path = out.with_extension("public.json");
            recorder_core::sign::write_secret(&private_path, &format!("{private}\n"))?;
            std::fs::write(
                &public_path,
                serde_json::to_string_pretty(&public).map_err(|e| e.to_string())? + "\n",
            )
            .map_err(|e| e.to_string())?;
            eprintln!(
                "wrote {} and {}",
                private_path.display(),
                public_path.display()
            );
            Ok(())
        }
        Command::Init {
            dir,
            estate,
            tenant,
            shape,
            fail_mode,
            when_full,
            principal,
            force,
        } => init(InitArgs {
            dir,
            estate,
            tenant,
            shape,
            fail_mode,
            when_full,
            principal,
            force,
        }),
        Command::Verify {
            config,
            receipt,
            trust_root,
            checkpoint,
            chain,
        } => verify_cmd(&Checking {
            config: config.clone(),
            receipt,
            trust_root,
            checkpoint,
            chain,
        }),
        Command::Read {
            config,
            receipt,
            trust_root,
            checkpoint,
            chain,
        } => read_cmd(&Checking {
            config: config.clone(),
            receipt,
            trust_root,
            checkpoint,
            chain,
        }),
        Command::TrustRoot {
            public_key,
            key_id,
            not_before,
            not_after,
            out,
        } => {
            let text = std::fs::read_to_string(&public_key)
                .map_err(|e| format!("{}: {e}", public_key.display()))?;
            let jwk: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let tenant = key_id
                .split('/')
                .next()
                .ok_or("key_id is <tenant_id>/<epoch>")?;
            let root = json!({
                "schema": "trust-root/v1",
                "issued_at": time::now(),
                "keys": [{
                    "key_id": key_id,
                    "tenant_id": tenant,
                    "alg": receipt_core::keys::ALG,
                    "not_before": not_before,
                    "not_after": not_after,
                    "public_key": jwk,
                }],
                "logs": [],
            });
            std::fs::write(
                &out,
                serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n",
            )
            .map_err(|e| format!("{}: {e}", out.display()))?;
            eprintln!("wrote {}", out.display());
            Ok(())
        }
        Command::Tap {
            config,
            dry_run,
            quiet,
            upstream,
        } => tap(Config::load(&config)?, dry_run, quiet, upstream),
        Command::Anchor { config, dry_run } => anchor(Config::load(&config)?, dry_run),
        Command::Ship { config, follow } => ship(Config::load(&config)?, follow),
        Command::Policy {
            bundle,
            fixtures,
            estate,
            bench,
            sign_with,
            key_id,
        } => match sign_with {
            Some(key) => policy_sign(&bundle, &key, &key_id),
            None => policy_harness(&bundle, fixtures.as_deref(), &estate, bench),
        },
        Command::Replay {
            config,
            capture,
            dry_run,
        } => replay(Config::load(&config)?, &capture, dry_run),
        #[cfg(feature = "switch")]
        Command::Switch { what } => {
            if let SwitchCommand::Systems { json } = what {
                return switch::systems(json);
            }
            if let SwitchCommand::Config { json } = what {
                return switch::config_block(json);
            }
            let (config, args, run) = match what {
                SwitchCommand::Off {
                    config,
                    target,
                    reason,
                } => (
                    config,
                    switch::Args {
                        target: Some(target),
                        reason: Some(reason),
                        plan: None,
                        confirm: None,
                    },
                    switch::off as fn(Config, switch::Args) -> Result<(), String>,
                ),
                SwitchCommand::On {
                    config,
                    target,
                    reason,
                } => (
                    config,
                    switch::Args {
                        target: Some(target),
                        reason: Some(reason),
                        plan: None,
                        confirm: None,
                    },
                    switch::on as fn(Config, switch::Args) -> Result<(), String>,
                ),
                SwitchCommand::Run {
                    config,
                    plan,
                    confirm,
                } => (
                    config,
                    switch::Args {
                        target: None,
                        reason: None,
                        plan: Some(plan),
                        confirm: Some(confirm),
                    },
                    switch::run as fn(Config, switch::Args) -> Result<(), String>,
                ),
                SwitchCommand::Follow { config, once } => (
                    config,
                    switch::Args {
                        target: None,
                        reason: None,
                        plan: None,
                        // `once` travels in `confirm` rather than in a field of its own:
                        // it exists so a test and a first run can see one pass of the
                        // loop, and a flag on Args would read as a guardrail.
                        confirm: once.then(|| "once".to_string()),
                    },
                    switch::follow as fn(Config, switch::Args) -> Result<(), String>,
                ),
                SwitchCommand::Show { config, plan } => (
                    config,
                    switch::Args {
                        target: None,
                        reason: None,
                        plan: Some(plan),
                        confirm: None,
                    },
                    switch::show as fn(Config, switch::Args) -> Result<(), String>,
                ),
                SwitchCommand::Stop { config, plan } => (
                    config,
                    switch::Args {
                        target: None,
                        reason: None,
                        plan: Some(plan),
                        confirm: None,
                    },
                    switch::stop as fn(Config, switch::Args) -> Result<(), String>,
                ),
                // Answered above, before a configuration is loaded: what this build can
                // reach does not depend on one.
                SwitchCommand::Systems { .. } | SwitchCommand::Config { .. } => unreachable!(),
            };
            run(Config::load(&config)?, args)
        }
        Command::Gateway {
            config,
            listen,
            upstream,
            principal_header,
            caller_header,
            caller_name,
            max_body_bytes,
            timeout_ms,
            card_refresh_secs,
            switch_listen,
            switch_token_file,
            switch_list,
            dry_run,
            quiet,
        } => gateway(
            Config::load(&config)?,
            GatewayArgs {
                listen,
                upstream,
                principal_header,
                caller_header,
                caller_name,
                max_body_bytes,
                timeout_ms,
                card_refresh_secs,
                switch_listen,
                switch_token_file,
                switch_list,
                dry_run,
                quiet,
            },
        ),
    }
}

/// Records traffic that something else observed. The adapters are pure functions, so a
/// capture replayed here produces the same record the recorder would have written at the
/// time, which is what makes a customer's captured problem reproducible on our side.
fn replay(config: Config, capture: &std::path::Path, dry_run: bool) -> Result<(), String> {
    let text =
        std::fs::read_to_string(capture).map_err(|e| format!("{}: {e}", capture.display()))?;
    let entries = parse_capture(&text)?;
    if entries.is_empty() {
        return Err(format!("{}: no entries", capture.display()));
    }

    let (engine, fallback) = engine_for(&config)?;
    let mut chain = Chain::open(&config)?;
    let principal = principal(&config);
    // Read once, here, so that a key file nobody can read stops a replay before it has
    // written half a chain.
    let selectors = config.selectors()?;
    let deployment = Deployment {
        principal: &principal,
        estate: &config.recorder.estate,
        selectors: &selectors,
    };

    let mut dropped = 0u64;
    let mut missing: Option<(u64, u64)> = None;
    for (n, entry) in entries.iter().enumerate() {
        let observed = match entry.observe(&deployment) {
            Ok(observed) => observed,
            Err(e) => {
                // An exchange no adapter records is session traffic, not a failure.
                eprintln!("provaneo-recorder: entry {}: {e}", n + 1);
                continue;
            }
        };
        let decision = decide(engine.as_ref(), fallback.as_ref(), &observed);
        if dry_run {
            eprintln!(
                "{}",
                serde_json::to_string_pretty(&chain.preview(&observed, decision.as_ref()))
                    .expect("a receipt serialises")
            );
            continue;
        }
        let recorded = chain.record(&observed, decision.as_ref())?;
        // What the spool did, not what we asked it to do. Counting a dropped receipt as
        // written would be this product telling the exact lie it exists to prevent.
        match recorded.wrote {
            Wrote::Appended => eprintln!(
                "provaneo-recorder: receipt {} sequence {} {}",
                recorded.receipt["receipt_id"].as_str().unwrap_or("?"),
                recorded.sequence,
                recorded.digest
            ),
            Wrote::Dropped(policy) => {
                dropped += 1;
                missing = Some(match missing {
                    None => (recorded.sequence, recorded.sequence),
                    Some((first, last)) => {
                        (first.min(recorded.sequence), last.max(recorded.sequence))
                    }
                });
                eprintln!(
                    "provaneo-recorder: spool full. The receipt at sequence {} was dropped, \
                     because you chose {}, so it is missing from the spool.",
                    recorded.sequence,
                    chosen(policy)
                );
            }
        }
    }
    if !dry_run {
        eprintln!(
            "provaneo-recorder: {} receipt{} written and {} dropped, from {} entries, head {}",
            chain.spool().written(),
            plural(chain.spool().written()),
            chain.spool().dropped(),
            entries.len(),
            chain.head()
        );
        if let Some((first, last)) = missing {
            report_missing(first, last, dropped);
        }
        if dropped > 0 && chain.spool().stopped() {
            eprintln!(
                "provaneo-recorder: the spool reached its cap and overflow is `stop`, so \
                 recording stopped before the capture was finished."
            );
        }
    }
    Ok(())
}

/// One entry a line, a JSON array of entries, or a single entry. All three turn up: the
/// first from a proxy, the second from a test harness, the third from somebody pasting
/// one exchange into a file to ask what it would have recorded.
fn parse_capture(text: &str) -> Result<Vec<Entry>, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(items)) => items
            .iter()
            .map(|item| Entry::parse(&item.to_string()))
            .collect(),
        Ok(Value::Object(_)) => Ok(vec![Entry::parse(text)?]),
        _ => text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(Entry::parse)
            .collect(),
    }
}

/// An observation on its way to the chain. The proxy threads hand these over and carry
/// on; nothing in the path of the traffic waits for a receipt to be written.
struct Event {
    context: mcp::Context,
    request: Value,
    response: Option<Value>,
    latency_ms: u64,
}

/// How many observations may wait to be written. At about 1.5 KB each this is a couple of
/// megabytes, and it is deep enough to absorb a burst several times the longest pause the
/// writer takes.
const QUEUE: usize = 1024;

fn tap(config: Config, dry_run: bool, quiet: bool, upstream: Vec<String>) -> Result<(), String> {
    if config.recorder.shape != Shape::Tap {
        return Err(format!(
            "this configuration is for the {:?} shape, and `tap` runs the tap shape",
            config.recorder.shape
        ));
    }

    let (engine, fallback) = engine_for(&config)?;
    let mut chain = Chain::open(&config)?;
    let mut child = Child::new(&upstream[0])
        .args(&upstream[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("{}: {e}", upstream[0]))?;

    let session = Arc::new(Mutex::new(Session::new(mcp::Context {
        revision: None,
        transport: "stdio".into(),
        session_id: format!("ses_{}", ulid::new(time::now_ms())),
        client: None,
        server: None,
        tool_definition: None,
        principal: principal(&config),
        estate: config.recorder.estate.clone(),
        // Read at startup, so a key file that cannot be read refuses to start rather
        // than quietly recording no facets for a week.
        selectors: config.selectors()?,
    })));

    // The queue between the hot path and the writer is BOUNDED. Unbounded, a burst that
    // outruns signing would be absorbed as memory and the recorder would grow without a
    // ceiling, which is the one thing a component installed beside somebody else's agent
    // must never do. Full, it behaves as the operator's overflow choice says.
    let (tx, rx) = sync_channel::<Event>(QUEUE);

    // Off unless the operator asked for it, and bound before the first receipt is
    // written, so that a port already in use is said at startup and the written total
    // matches what a reader of the spool counts.
    let watching = Arc::new(Watching::start(&config, "tap")?);
    let writing_watch = Arc::clone(&watching);

    if dry_run {
        eprintln!("provaneo-recorder: dry run. Receipts are printed and nothing is written.");
    } else {
        configuration_receipt(
            &mut chain,
            &config,
            &upstream,
            engine.as_ref(),
            fallback.as_ref(),
            &watching,
        )?;
    }

    // The writer owns the chain, the key and the spool. It is the only thread that
    // writes, which is what makes the sequence monotonic without a lock around it.
    let writer = thread::spawn(move || {
        let mut gaps = 0u64;
        let mut missing: Option<(u64, u64)> = None;
        for event in rx {
            let pair = mcp::Pair {
                request: &event.request,
                response: event.response.as_ref(),
                latency_ms: Some(event.latency_ms),
            };
            let observed = match mcp::observe(&event.context, &pair) {
                Ok(observed) => observed,
                Err(e) => {
                    eprintln!("provaneo-recorder: {e}");
                    continue;
                }
            };
            let decision = decide(engine.as_ref(), fallback.as_ref(), &observed);
            if dry_run {
                // Printed on stderr, never on stdout: in the tap shape stdout belongs to
                // the protocol, and a recorder that writes into it has broken the thing
                // it was installed to observe.
                eprintln!(
                    "{}",
                    serde_json::to_string_pretty(&chain.preview(&observed, decision.as_ref()))
                        .expect("a receipt serialises")
                );
                continue;
            }
            match chain.record(&observed, decision.as_ref()) {
                Ok(recorded) => match recorded.wrote {
                    Wrote::Appended => {
                        writing_watch.recorded(&recorded);
                        if !quiet {
                            eprintln!(
                                "provaneo-recorder: receipt {} sequence {} {}",
                                recorded.receipt["receipt_id"].as_str().unwrap_or("?"),
                                recorded.sequence,
                                recorded.digest
                            );
                        }
                    }
                    Wrote::Dropped(policy) => {
                        writing_watch.dropped();
                        gaps += 1;
                        missing = Some(match missing {
                            None => (recorded.sequence, recorded.sequence),
                            Some((first, last)) => {
                                (first.min(recorded.sequence), last.max(recorded.sequence))
                            }
                        });
                        eprintln!(
                            "provaneo-recorder: spool full. The receipt at sequence {} was \
                             dropped, because you chose {}, so it is missing from the spool.",
                            recorded.sequence,
                            chosen(policy)
                        );
                    }
                },
                Err(e) => eprintln!("provaneo-recorder: receipt not written: {e}"),
            }
        }
        if let Some((first, last)) = missing {
            report_missing(first, last, gaps);
        }
        chain
    });

    let mut to_child = child.stdin.take().expect("stdin is piped");
    let from_child = child.stdout.take().expect("stdout is piped");

    let upstream_session = Arc::clone(&session);
    let upstream_tx = tx.clone();
    // Counted and reported, because an observation that never reached the chain spent no
    // sequence number and so leaves no mark of its own.
    let behind = Arc::new(AtomicU64::new(0));
    let stopped = Arc::new(AtomicBool::new(false));
    let overflow = config.overflow();
    let behind_count = Arc::clone(&behind);
    let reader_behind = Arc::clone(&behind);
    let reader_stopped = Arc::clone(&stopped);
    let reader_watch = Arc::clone(&watching);
    // Whether the server ever said one protocol message. A server that exits having said
    // nothing is almost always a command that did not start, and the tap used to wait on
    // a client that was never going to speak to it again.
    let spoke = Arc::new(AtomicBool::new(false));
    let reader_spoke = Arc::clone(&spoke);
    let reader = thread::spawn(move || {
        let mut out = std::io::stdout();
        for line in BufReader::new(from_child).lines() {
            let Ok(line) = line else { break };
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                reader_spoke.store(true, Ordering::Relaxed);
                let mut session = upstream_session.lock().expect("session lock");
                session.learn(&message);
                if let Some(id) = message.get("id") {
                    if let Some(pending) = session.take_pending(id) {
                        if mcp::is_tool_call(&pending.request) {
                            let tool = pending.request["params"]["name"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string();
                            if !reader_stopped.load(Ordering::Relaxed) {
                                let event = Event {
                                    context: session.context_for(&tool),
                                    request: pending.request,
                                    response: Some(message.clone()),
                                    latency_ms: time::now_ms().saturating_sub(pending.at_ms),
                                };
                                // try_send, never send. Blocking here would make the writer's
                                // pace the agent's pace, so a slow disk would become a slow
                                // agent. Dropping and counting is the honest trade, and the
                                // count is printed at the end of the run.
                                if let Err(TrySendError::Full(_)) = upstream_tx.try_send(event) {
                                    reader_watch.lost_before_recording();
                                    let n = reader_behind.fetch_add(1, Ordering::Relaxed) + 1;
                                    if overflow == Overflow::Stop {
                                        reader_stopped.store(true, Ordering::Relaxed);
                                        eprintln!(
                                            "provaneo-recorder: the writer cannot keep up and \
                                             overflow is `stop`, so recording has stopped. A \
                                             tap cannot refuse a call, so the traffic is still \
                                             being forwarded untouched."
                                        );
                                    } else if n == 1 {
                                        eprintln!(
                                            "provaneo-recorder: the writer cannot keep up. \
                                             Observations are being dropped before they reach \
                                             the chain, so they leave no sequence number \
                                             behind. This is what anchoring exists for."
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if writeln!(out, "{line}").is_err() || out.flush().is_err() {
                break;
            }
        }
    });

    // Two ways a tap ends, and it used to notice only one. The client closing its end is
    // the ordinary one. The other is the server exiting, and the pump below cannot see
    // that: it blocks on a read from the client, which has no reason to close. A tap
    // whose server had gone therefore sat there for ever, printing nothing, which is what
    // a mistyped server command looked like. Whichever happens first now ends the run.
    enum Ended {
        Client,
        Server(Option<std::process::ExitStatus>),
    }
    let (ended_tx, ended_rx) = sync_channel::<Ended>(2);

    let server_ended = ended_tx.clone();
    let waiter = thread::spawn(move || {
        let status = child.wait().ok();
        let _ = server_ended.send(Ended::Server(status));
    });

    let pump_session = Arc::clone(&session);
    thread::spawn(move || {
        for line in BufReader::new(std::io::stdin()).lines() {
            let Ok(line) = line else { break };
            if let Ok(message) = serde_json::from_str::<Value>(&line) {
                let mut session = pump_session.lock().expect("session lock");
                session.learn_request(&message);
                session.note_request(&message, time::now_ms());
            }
            if writeln!(to_child, "{line}").is_err() || to_child.flush().is_err() {
                break;
            }
        }
        // Closing the server's input is what lets it finish, so it happens here, on the
        // way out of the pump, rather than after a join this thread may never reach.
        drop(to_child);
        let _ = ended_tx.send(Ended::Client);
    });

    // One of the two, then account for every call that never came back: those are receipts
    // with an unknown outcome, not receipts we decline to write. The pump is left where it
    // is in the server case, blocked on a client read; it owns nothing the shutdown needs,
    // and the process is on its way out.
    let ended = ended_rx.recv().unwrap_or(Ended::Client);
    let _ = reader.join();
    let server_status = match ended {
        Ended::Client => {
            let _ = waiter.join();
            None
        }
        Ended::Server(status) => status,
    };
    unanswered(&session, &tx);
    drop(tx);
    let chain = writer.join().map_err(|_| "the writer thread failed")?;

    if !dry_run {
        eprintln!(
            "provaneo-recorder: {} receipt{} written, {} dropped, head {}",
            chain.spool().written(),
            plural(chain.spool().written()),
            chain.spool().dropped(),
            chain.head()
        );
        let behind = behind_count.load(Ordering::Relaxed);
        if behind > 0 {
            eprintln!(
                "provaneo-recorder: {behind} observation(s) never reached the chain, because \
                 the writer could not keep up. They hold no sequence number, so the chain \
                 cannot show them."
            );
        }
    }

    // Said last, under whatever was written, because it is the reason a run that looks
    // empty is empty. A warning and not an error: tapping a command that exits at once is
    // a real thing to do, to write a configuration receipt and nothing else, and that is
    // not a failure to report as one. What was a failure was saying nothing at all and
    // waiting for a client that had no reason to speak again.
    if !spoke.load(Ordering::Relaxed) && !dry_run {
        let how = match server_status {
            Some(status) => format!("{status}"),
            None => "it is not known how".into(),
        };
        eprintln!(
            "provaneo-recorder: the server said nothing before it ended ({how}), so nothing \
             was recorded but the configuration. If you expected tool calls, `{}` is the \
             command this ran: check it starts on its own, and that it speaks MCP over its \
             standard input and output rather than printing to them.",
            upstream.join(" ")
        );
    }
    Ok(())
}

/// Two questions have no default anywhere in this product, because both decide what happens
/// to somebody else's traffic and somebody else's evidence. `init` asks them in plain words
/// and refuses to guess.
/// What the operator typed for `init`, kept together so the dispatch stays legible.
struct InitArgs {
    dir: PathBuf,
    estate: String,
    tenant: String,
    shape: String,
    fail_mode: Option<String>,
    when_full: Option<String>,
    principal: Option<String>,
    force: bool,
}

fn init(args: InitArgs) -> Result<(), String> {
    let InitArgs {
        ref dir,
        ref estate,
        ref tenant,
        ref shape,
        fail_mode,
        when_full,
        ref principal,
        force,
    } = args;
    let dir: &std::path::Path = dir;
    let (estate, tenant, shape) = (estate.as_str(), tenant.as_str(), shape.as_str());
    let principal = principal.as_deref();
    let (Some(fail_mode), Some(when_full)) = (fail_mode, when_full) else {
        eprintln!(
            "Two choices are yours to make, and the recorder will not make them for you.\n\
             \n\
             1. What happens when your rules cannot be evaluated at all?\n\
             \x20  --fail-mode open     the action goes ahead and the receipt says the rules\n\
             \x20                       were not evaluated. Nothing is ever blocked.\n\
             \x20  --fail-mode closed   the action is refused and the receipt says why. It\n\
             \x20                       needs a mediating shape and a policy bundle being\n\
             \x20                       enforced, neither of which `init` writes, so set it\n\
             \x20                       in the file once you have a bundle. Think about it\n\
             \x20                       before you choose it: it stops your own agents when\n\
             \x20                       the rules cannot be read.\n\
             \n\
             2. What happens when the spool fills up?\n\
             \x20  --when-full keep-oldest  new receipts are lost and the history is kept.\n\
             \x20  --when-full keep-newest  old receipts are lost and recording continues.\n\
             \x20  --when-full stop         nothing further is recorded. A tap goes on\n\
             \x20                           forwarding, because it cannot refuse a call; a\n\
             \x20                           gateway or sidecar refuses calls instead of\n\
             \x20                           letting them past unrecorded.\n\
             \n\
             If you are trying this out, this is the usual pair:\n\
             \x20  provaneo-recorder init --fail-mode open --when-full keep-oldest\n"
        );
        return Err("both choices are needed".into());
    };

    let mediates = match shape {
        "tap" => false,
        "gateway" | "sidecar" => true,
        other => {
            return Err(format!(
                "--shape is tap, gateway or sidecar, not `{other}`. tap records an MCP \
                 server's traffic without standing in its path; gateway and sidecar are the \
                 address agents send to."
            ))
        }
    };
    let fail_mode = match fail_mode.as_str() {
        "open" => "fail_open",
        // A tap cannot refuse an action, so the pair is refused here rather than written
        // into a file that will not load.
        "closed" if !mediates => {
            return Err(
                "`--fail-mode closed` means the call is refused when your rules cannot be \
                 evaluated, and a tap can never refuse a call, so that pair would promise a \
                 stop it cannot make. Use `--fail-mode open` with a tap, or `--shape gateway` \
                 if you want a shape that can close."
                    .into(),
            )
        }
        // And a mediating shape only refuses while it is enforcing a bundle. `init`
        // writes no bundle, so this would write a file that does not load.
        "closed" => {
            return Err(
                "`--fail-mode closed` means the call is refused when your rules cannot be \
                 evaluated, and nothing is refused until a policy bundle is being enforced. \
                 `init` does not write a bundle, so use `--fail-mode open` now and change \
                 fail_mode in recorder.toml when you set policy.mode to enforced with a \
                 bundle beside it."
                    .into(),
            )
        }
        other => return Err(format!("--fail-mode is open or closed, not `{other}`")),
    };
    let overflow = match when_full.as_str() {
        "keep-oldest" => "drop_newest",
        "keep-newest" => "drop_oldest",
        "stop" => "stop",
        other => {
            return Err(format!(
                "--when-full is keep-oldest, keep-newest or stop, not `{other}`"
            ))
        }
    };

    // Checked before anything is written, because a refusal leaves no half-made folder.
    // The value goes into a TOML string and then verbatim into every receipt, so a quote, a
    // backslash or a control character is refused rather than escaped: it would be
    // unreadable in the record even if the file parsed.
    if let Some(subject) = principal {
        if subject.is_empty()
            || subject
                .chars()
                .any(|c| c == '"' || c == '\\' || c.is_control())
        {
            return Err(format!(
                "--for takes a plain name, such as a username or a staff number. \
                 `{subject}` cannot be recorded as it stands, because it is empty or contains \
                 a quote, a backslash or a control character, and this value appears in every \
                 receipt exactly as typed."
            ));
        }
    }

    std::fs::create_dir_all(dir.join("keys")).map_err(|e| format!("{}: {e}", dir.display()))?;
    let config_path = dir.join("recorder.toml");
    let key_path = dir.join("keys").join("tenant.private");
    let root_path = dir.join("trust-root.json");
    for path in [&config_path, &key_path, &root_path] {
        if path.exists() && !force {
            return Err(format!(
                "{} is already here. Pass --force to overwrite it.",
                path.display()
            ));
        }
    }

    let epoch = time::now()[..7].to_string();
    let (private, public) = sign::keygen()?;
    recorder_core::sign::write_secret(&key_path, &private)?;
    let public_path = dir.join("keys").join("tenant.public.json");
    std::fs::write(
        &public_path,
        serde_json::to_string_pretty(&public).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| format!("{}: {e}", public_path.display()))?;

    // A trust root for one tenant and one epoch. A reader needs it to check a signature,
    // and it holds public keys only, so it is the file you hand to anybody.
    let (not_before, not_after) = epoch_window(&epoch);
    let root = json!({
        "schema": "trust-root/v1",
        "issued_at": time::now(),
        "keys": [{
            "key_id": format!("{tenant}/{epoch}"),
            "tenant_id": tenant,
            "alg": receipt_core::keys::ALG,
            "not_before": not_before,
            "not_after": not_after,
            "public_key": public,
        }],
        "logs": [],
    });
    std::fs::write(
        &root_path,
        serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| format!("{}: {e}", root_path.display()))?;

    // The principal is declared, never inferred. MCP carries no human identity, so if the
    // operator does not say who the agent is acting for, the honest answer is nobody, and
    // the receipt says `system` rather than guessing.
    let principal_block = match principal {
        Some(subject) => {
            if subject.contains('@') {
                eprintln!(
                    "provaneo-recorder: `{subject}` looks like an email address, and it will \
                     appear in every receipt exactly as typed. A username or staff number is \
                     usually the better thing to record."
                );
            }
            format!(
                "\n[principal]\n# Declared by you with --for. The recorder records this, it does \
                 not check it.\ntype = \"human\"\nsubject = \"{subject}\"\n"
            )
        }
        None => "\n[principal]\n# Nobody was named with --for, so receipts say nobody was named.\n\
                 # The protocol carries no human identity and the recorder never guesses one.\n\
                 type = \"system\"\n"
            .to_string(),
    };

    let shape_note = match shape {
        "gateway" => {
            "gateway is the address agents send to. It forwards every byte, and it \
                      can refuse a call."
        }
        "sidecar" => {
            "sidecar is the address one agent sends to. It forwards every byte, and \
                      it can refuse a call."
        }
        _ => "tap forwards every byte untouched and can never refuse or alter a call.",
    };
    let config = format!(
        r#"schema = "recorder/v1"

[recorder]
# {shape_note}
shape = "{shape}"
estate = "{estate}"
# Who is answerable for this agent, as your organisation names them. Copied verbatim into
# every receipt and checked by nothing: it says who was declared responsible, never who
# approved an action. Left out, no receipt carries an owner.
# owner = "platform-team"
# Chosen by you with --fail-mode. There is no default for this anywhere.
fail_mode = "{fail_mode}"
{principal_block}
[tenant]
id = "{tenant}"
epoch = "{epoch}"
private_key = "keys/tenant.private"
trust_root = "trust-root.json"

[spool]
path = "receipts.jsonl"
max_bytes = 67108864
# Chosen by you with --when-full. There is no default for this either.
overflow = "{overflow}"
"#
    );
    std::fs::write(&config_path, config).map_err(|e| format!("{}: {e}", config_path.display()))?;

    eprintln!("Ready. In {}:", dir.display());
    eprintln!("  recorder.toml        what you chose");
    eprintln!("  keys/tenant.private  the signing key. Nobody else needs this file");
    eprintln!("  trust-root.json      the public half. Hand this to anybody checking a receipt");
    eprintln!();
    match principal {
        Some(subject) => eprintln!("Receipts will say the agent acted for {subject}."),
        None => eprintln!(
            "Receipts will say nobody was named, because you did not pass --for. Pass it \
             and run again to name the person the agent acts for."
        ),
    }
    eprintln!();
    if mediates {
        eprintln!("Put the recorder in front of the agent your agents call, and point them");
        eprintln!("at the recorder instead of at it:");
        eprintln!(
            "  provaneo-recorder gateway --config recorder.toml \\\n    --listen \
             127.0.0.1:8080 --upstream https://<the agent they call>"
        );
    } else {
        eprintln!("Put the recorder in front of the tool server your agent calls:");
        eprintln!("  provaneo-recorder tap --config recorder.toml -- <your server command>");
    }
    eprintln!("Then read the receipt it wrote:");
    eprintln!("  provaneo-recorder verify");
    Ok(())
}

/// The epoch names the month the key was made in. Its validity window runs from the start
/// of that month to a year later, because the checker requires a receipt's issued_at to
/// fall inside the window of the epoch that signed it: a window of one calendar month
/// would mean every receipt written after the month turned failed its own check, which
/// looks like tampering and is not. Rotation is a new epoch and a new key, and receipts
/// signed under an earlier epoch stay checkable because the trust root keeps it.
fn epoch_window(epoch: &str) -> (String, String) {
    let (year, month) = epoch.split_once('-').unwrap_or(("2026", "12"));
    let year: i64 = year.parse().unwrap_or(2026);
    let month: i64 = month.parse().unwrap_or(12);
    (
        format!("{year:04}-{month:02}-01T00:00:00Z"),
        format!("{:04}-{month:02}-01T00:00:00Z", year + 1),
    )
}

/// Checks a receipt with the same code the published reader uses, so the answer here and
/// the answer anybody else gets are the same answer.
/// What a check was given to work from. A receipt somebody sends you arrives with
/// neither a spool nor a configuration, so each of these stands on its own.
struct Checking {
    config: PathBuf,
    receipt: Option<PathBuf>,
    trust_root: Option<PathBuf>,
    checkpoint: Option<PathBuf>,
    chain: Option<PathBuf>,
}

fn verify_cmd(asked: &Checking) -> Result<(), String> {
    let (_, report) = checked(asked)?;
    report::print(&report);
    if report.passed() {
        Ok(())
    } else {
        Err(CHECK_FAILED.into())
    }
}

/// The same receipt and the same checks as `verify`, said in sentences. It exits the same
/// way, because a receipt that fails its checks must not read as reassuring prose.
fn read_cmd(asked: &Checking) -> Result<(), String> {
    let (one, report) = checked(asked)?;
    plain::print(&one.value, Some(&report));
    if report.passed() {
        Ok(())
    } else {
        Err(CHECK_FAILED.into())
    }
}

/// Where the trust root is: what the configuration says, or beside the configuration
/// itself, which is where `init` puts it. One place, so `validate` and `verify` cannot
/// disagree about which file is missing.
fn trust_root_path(config_path: &std::path::Path, config: &Config) -> std::path::PathBuf {
    config.tenant.trust_root.clone().unwrap_or_else(|| {
        config_path
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join("trust-root.json")
    })
}

/// Finds the receipt both commands work on and checks it. One path, so the two can never
/// disagree about what was checked or which receipt it was.
fn checked(
    asked: &Checking,
) -> Result<(receipt_core::receipt::Receipt, receipt_core::verify::Report), String> {
    // A receipt that arrives by itself is the ordinary case for a reader: they were sent
    // one file. So a named receipt is checked on its own terms, and the configuration and
    // the spool are read only where they exist and can say something about it.
    let named = asked.receipt.is_some();
    let config = match Config::load(&asked.config) {
        Ok(config) => Some(config),
        Err(e) => {
            match (named, asked.trust_root.is_some()) {
                (true, true) => None,
                // Somebody sent this person a receipt and nothing else. Saying only that
                // recorder.toml is missing leaves them looking for a file they were never
                // given, so the way through is named here.
                (true, false) => {
                    return Err(format!(
                        "{e}\nTo check a receipt without a configuration of the recorder \
                         that wrote it, pass the published trust root with --trust-root, \
                         and a chain segment with --chain if you have one."
                    ))
                }
                (false, _) => return Err(e),
            }
        }
    };

    // The chain check compares a receipt against the run it came from, so it means
    // nothing without that run. Absent, it is reported as not checked rather than
    // refused: a receipt is no less valid for having been sent on its own.
    let segment = match asked.chain.as_deref() {
        Some(path) => read_segment(path)?,
        None => match config.as_ref() {
            Some(config) => read_segment(&config.spool.path).unwrap_or_default(),
            None => Vec::new(),
        },
    };
    if segment.is_empty() && !named {
        let spool = config
            .as_ref()
            .map(|c| c.spool.path.display().to_string())
            .unwrap_or_default();
        return Err(format!("{spool}: no receipts yet. Record something first."));
    }

    let one = match asked.receipt.as_deref() {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            receipt_core::receipt::Receipt::from_json(&text)
                .map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => segment.last().expect("not empty").clone(),
    };

    let root_path = match (asked.trust_root.as_deref(), config.as_ref()) {
        (Some(path), _) => path.to_path_buf(),
        (None, Some(config)) => trust_root_path(&asked.config, config),
        (None, None) => unreachable!("no configuration is only reached with a trust root"),
    };
    let trust_root = match std::fs::read_to_string(&root_path) {
        Ok(text) => Some(
            receipt_core::keys::TrustRoot::from_json(&text)
                .map_err(|e| format!("{}: {e}", root_path.display()))?,
        ),
        // Refused, not warned past. A warning on one stream and a success code on the
        // other is the worst of both: a person reads that nothing was checked and a
        // script is told the receipt passed.
        Err(e) => {
            return Err(format!(
                "{}: {e}\n\
                 There is no trust root to check the signature against, so this receipt \
                 cannot be checked at all. `init` writes that file beside the configuration \
                 as trust-root.json; point `trust_root` in recorder.toml at it, pass it with \
                 --trust-root, or pass the configuration that made these receipts.",
                root_path.display()
            ))
        }
    };

    let checkpoint = match asked.checkpoint.as_deref() {
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            Some(
                serde_json::from_str::<receipt_core::anchor::Checkpoint>(&text)
                    .map_err(|e| format!("{}: {e}", path.display()))?,
            )
        }
        None => None,
    };

    let report = receipt_core::verify::verify(&receipt_core::verify::Inputs {
        receipt: &one,
        trust_root: trust_root.as_ref(),
        segment: (!segment.is_empty()).then_some(&segment),
        checkpoint: checkpoint.as_ref(),
    });
    Ok((one, report))
}

fn read_segment(path: &std::path::Path) -> Result<Vec<receipt_core::receipt::Receipt>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    // A segment is written one receipt a line in the spool and as a JSON array by the
    // reader's own vectors. Both are read here, because a person checking a receipt has
    // whichever of the two they were sent.
    if let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(&text) {
        return items
            .into_iter()
            .map(|item| {
                receipt_core::receipt::Receipt::from_json(&item.to_string())
                    .map_err(|e| format!("{}: {e}", path.display()))
            })
            .collect();
    }
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            receipt_core::receipt::Receipt::from_json(line)
                .map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect()
}

/// A gap is said the same way the reader says it, because a person meets both and a
/// difference in wording between the two makes them doubt both. The reader names the
/// sequence numbers that are missing from a segment; so does this.
/// Plain English in the places an operator reads, including when the number is one.
fn plural(n: u64) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// The operator chose with `--when-full`, so the summary says it back in their words
/// rather than in the name the code uses for it.
fn chosen(policy: Overflow) -> &'static str {
    match policy {
        Overflow::DropNewest => "keep-oldest",
        Overflow::DropOldest => "keep-newest",
        Overflow::Stop => "stop",
    }
}

fn report_missing(first: u64, last: u64, count: u64) {
    if first == last {
        eprintln!(
            "provaneo-recorder: 1 receipt is missing from the spool, at sequence {first}. A \
             reader checking this chain will report it as missing."
        );
    } else {
        eprintln!(
            "provaneo-recorder: {count} receipts are missing from the spool, between sequence \
             {first} and sequence {last}. A reader checking this chain will report them as \
             missing."
        );
    }
}

/// A call with no response is recorded with `unknown`, because the alternative is a
/// silent hole in the record of a session that was interrupted, which is exactly the
/// session somebody will want to read.
fn unanswered(session: &Arc<Mutex<Session>>, tx: &SyncSender<Event>) {
    let mut session = session.lock().expect("session lock");
    for pending in session.drain_pending() {
        if mcp::is_tool_call(&pending.request) {
            let tool = pending.request["params"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let _ = tx.send(Event {
                context: session.context_for(&tool),
                request: pending.request,
                response: None,
                latency_ms: time::now_ms().saturating_sub(pending.at_ms),
            });
        }
    }
}

fn principal(config: &Config) -> Value {
    let mut principal = serde_json::Map::new();
    principal.insert("type".into(), json!(config.principal.kind));
    if let Some(subject) = &config.principal.subject {
        principal.insert("subject".into(), json!(subject));
    }
    if let Some(idp) = &config.principal.idp {
        principal.insert("idp".into(), json!(idp));
    }
    if let Some(delegation) = &config.principal.delegation_id {
        principal.insert("delegation_id".into(), json!(delegation));
    }
    Value::Object(principal)
}

/// What the recorder says about itself, where the operator asked for it.
///
/// Off unless a `[telemetry]` section names an address: no port is opened and nothing is
/// sent. On, it is two independent things, either of which can be configured alone: the
/// counters on an endpoint their scraper reads, and one span per recorded action to the
/// collector they named.
///
/// The ids of a span are taken from the receipt's own digest rather than from a random
/// number. Two reasons. An investigator holding a receipt can work out the trace it
/// belongs to without us, and a replay of the same capture produces the same ids, which
/// makes a trace as reproducible as the record it describes.
struct Watching {
    metrics: Option<Arc<Metrics>>,
    traces: Option<Traces>,
}

impl Watching {
    /// Binds the port and starts the sender, or returns the reason it could not.
    ///
    /// A port already in use stops the recorder here rather than at the first scrape: an
    /// operator who asked to be able to watch this thing should be told at startup that
    /// they cannot, not discover it from a blank dashboard a week later.
    fn start(config: &Config, shape: &str) -> Result<Self, String> {
        let Some(telemetry) = &config.telemetry else {
            return Ok(Self {
                metrics: None,
                traces: None,
            });
        };
        let metrics = match &telemetry.metrics_addr {
            None => None,
            Some(addr) => {
                let addr: std::net::SocketAddr = addr.parse().expect("validated on load");
                let metrics = Metrics::new();
                let (bound, _handle) = recorder_telemetry::serve(
                    addr,
                    Arc::clone(&metrics),
                    env!("CARGO_PKG_VERSION").to_string(),
                    shape.to_string(),
                )
                .map_err(|e| format!("telemetry.metrics_addr {addr}: {e}"))?;
                eprintln!("provaneo-recorder: counters at http://{bound}/metrics");
                Some(metrics)
            }
        };
        let traces = telemetry.otlp_endpoint.as_ref().map(|endpoint| {
            let (traces, _handle) = Traces::start(
                endpoint.clone(),
                telemetry.otlp_token_file.clone(),
                telemetry.timeout_ms,
                telemetry.service_name.clone(),
                env!("CARGO_PKG_VERSION").to_string(),
            );
            eprintln!("provaneo-recorder: one span per action to {endpoint}");
            traces
        });
        Ok(Self { metrics, traces })
    }

    fn on(&self) -> bool {
        self.metrics.is_some() || self.traces.is_some()
    }

    /// The recorder's own note of how it was set up.
    ///
    /// Counted among the receipts written, so that total matches what a reader of the
    /// spool counts, and counted nowhere else: it is not an action, so it is not in the
    /// actions by outcome, and it is not sent as a span. The difference of one between
    /// the two totals is this receipt, once per run, and the help text says so.
    fn configured(&self, _recorded: &Recorded) {
        if let Some(metrics) = &self.metrics {
            Metrics::count(&metrics.written);
        }
    }

    /// One action, recorded. Counted, and sent as a span where a collector is configured.
    fn recorded(&self, recorded: &Recorded) {
        if !self.on() {
            return;
        }
        let receipt = &recorded.receipt;
        let string = |path: &[&str]| -> Option<String> {
            let mut at = receipt;
            for step in path {
                at = at.get(step)?;
            }
            at.as_str().map(str::to_string)
        };
        let outcome = string(&["outcome", "status"]).unwrap_or_else(|| "unrecorded".into());
        let decision = string(&["policy", "decision"]);

        if let Some(metrics) = &self.metrics {
            metrics.recorded(&outcome, decision.as_deref());
        }

        let Some(traces) = &self.traces else {
            return;
        };
        // The digest is sha256 over the canonical form, so the first 24 bytes of it are
        // as good a pair of ids as a random number and carry nothing but the hash.
        let hex = recorded.digest.trim_start_matches("sha256:");
        if hex.len() < 48 {
            return;
        }
        let latency_ms = receipt
            .get("outcome")
            .and_then(|outcome| outcome.get("latency_ms"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        // The clock now rather than the receipt's own timestamp: the two are milliseconds
        // apart, the receipt's is text in a format this binary has no reason to parse,
        // and a trace is read against the collector's own clock anyway.
        let issued_ms: u64 = time::now_ms();
        traces.push(Span {
            trace_id: hex[0..32].to_string(),
            span_id: hex[32..48].to_string(),
            name: string(&["action", "tool"]).unwrap_or_else(|| "action".into()),
            started_unix_nanos: (issued_ms.saturating_sub(latency_ms)) as u128 * 1_000_000,
            duration_nanos: latency_ms as u128 * 1_000_000,
            tool: string(&["action", "tool"]).unwrap_or_default(),
            protocol: string(&["action", "protocol"]).unwrap_or_default(),
            estate: string(&["action", "resource", "estate"])
                .or_else(|| string(&["estate"]))
                .unwrap_or_default(),
            ok: outcome == "succeeded",
            outcome,
            decision,
            receipt_id: string(&["receipt_id"]).unwrap_or_default(),
            sequence: receipt.get("sequence").and_then(Value::as_u64).unwrap_or(0),
        });
    }

    /// A receipt written and then lost, because the spool was full.
    fn dropped(&self) {
        if let Some(metrics) = &self.metrics {
            Metrics::count(&metrics.dropped);
        }
    }

    /// An observation lost before it became a receipt, which leaves no gap in the chain.
    fn lost_before_recording(&self) {
        if let Some(metrics) = &self.metrics {
            Metrics::count(&metrics.lost_before_recording);
        }
    }
}

/// The declared facets, as `name:transform`, sorted, for somebody reading the receipt.
fn declared_facets(config: &Config) -> Value {
    let mut facets: Vec<String> = config
        .selectors
        .iter()
        .map(|selector| format!("{}:{}", selector.name, selector.transform))
        .collect();
    facets.sort();
    json!(facets)
}

/// The same declarations in full, for the digest: enough that any change to what may be
/// recorded changes the hash, and nothing that is itself a secret.
fn declared_in_full(config: &Config) -> Value {
    json!(config
        .selectors
        .iter()
        .map(|selector| {
            json!({
                "name": selector.name,
                "from": selector.from,
                "transform": selector.transform.to_string(),
                "length": selector.length,
                "buckets": selector.buckets,
                "values": selector.values,
                // The path, not the key. A changed path is a changed declaration; the
                // bytes behind it are the customer's and are never recorded.
                "key_file": selector
                    .key_file
                    .as_ref()
                    .map(|path| path.display().to_string()),
            })
        })
        .collect::<Vec<Value>>())
}

/// The first receipt of a run records the choices the operator made, because a dropped
/// receipt is a gap in evidence and the reader of that gap is entitled to know it was
/// chosen rather than suffered.
fn configuration_receipt(
    chain: &mut Chain,
    config: &Config,
    upstream: &[String],
    engine: Option<&Engine>,
    fallback: Option<&Decision>,
    watching: &Watching,
) -> Result<(), String> {
    let settings = json!({
        "shape": format!("{:?}", config.recorder.shape).to_lowercase(),
        "fail_mode": format!("{:?}", config.fail_mode()).to_lowercase(),
        "overflow": format!("{:?}", config.overflow()).to_lowercase(),
        "spool_max_bytes": config.spool.max_bytes,
        "policy_mode": format!("{:?}", config.policy.mode).to_lowercase(),
        "upstream_argv_hash": hash_of(&json!(upstream)),
        // Which facets this run may record, and a digest of exactly how. A reader asking
        // why a facet appears in March and not in February is asking when the declaration
        // changed, and the answer has to be in the record rather than in somebody's
        // memory of a configuration file. The digest covers the names, the paths, the
        // transforms and their parameters. It never covers key material, which is not in
        // the configuration file at all.
        "selectors_declared": declared_facets(config),
        "selectors_hash": hash_of(&declared_in_full(config)),
    });
    let observed = Observed {
        action: json!({
            "protocol": "provaneo.recorder/v1",
            "transport": "local",
            "tool": "configuration",
            "params_hash": hash_of(&settings),
            "selectors": settings,
        }),
        principal: principal(config),
        agent: json!({
            "id": "provaneo-recorder",
            "name": "provaneo-recorder",
            "version": env!("CARGO_PKG_VERSION"),
            "runtime": "native",
        }),
        invocation: json!({ "trigger": "startup" }),
        outcome: json!({ "status": "succeeded" }),
        replayed: false,
        owner: None,
    };
    // The recorder's own startup is not traffic the customer wrote rules about, and
    // running their rules over it would put words in their mouth.
    let decision = undecided(engine, fallback, "not_a_protocol_action");
    let recorded = chain.record(&observed, decision.as_ref())?;
    watching.configured(&recorded);
    eprintln!(
        "provaneo-recorder: configuration receipt {} at sequence {}",
        recorded.receipt["receipt_id"].as_str().unwrap_or("?"),
        recorded.sequence
    );
    Ok(())
}

/// Loads the bundle a configuration names, if it names one.
///
/// In enforced mode a bundle that will not load is a refusal to start: starting would
/// mean an implicit allow, and this product does not have one. In observed mode the
/// recorder starts and every receipt records `not_evaluated` with the reason, because a
/// recorder that stops recording when the rules are broken has lost the evidence as
/// well as the rules.
fn engine_for(config: &Config) -> Result<(Option<Engine>, Option<Decision>), String> {
    let Some(path) = &config.policy.bundle else {
        return Ok((None, None));
    };
    match Bundle::load(path) {
        Ok(bundle) => {
            // Signed first, then valid: there is no point reporting on rules that are not
            // the ones their owner published.
            if let Some(key_path) = &config.policy.public_key {
                match signed_by(path, &bundle, key_path) {
                    Ok(key_id) => println!(
                        "provaneo-recorder: the policy bundle is signed by {key_id} and the \
                         files are the ones that were signed."
                    ),
                    Err(e) => {
                        if config.policy.mode == recorder_core::config::PolicyMode::Enforced {
                            return Err(e);
                        }
                        eprintln!("provaneo-recorder: {e}");
                        eprintln!(
                            "provaneo-recorder: rules are in observed mode, so this recorder \
                             is starting and every receipt will say the decision could not be \
                             relied on."
                        );
                        return Ok((None, Some(unevaluated("bundle_signature_invalid"))));
                    }
                }
            }
            let problems = bundle.validate();
            if !problems.is_empty() {
                let report = problems.join("\n  ");
                if config.policy.mode == recorder_core::config::PolicyMode::Enforced {
                    return Err(format!(
                        "{}: the bundle does not validate against its own schema:\n  {report}",
                        path.display()
                    ));
                }
                eprintln!(
                    "provaneo-recorder: {}: the bundle does not validate against its own \
                     schema:\n  {report}",
                    path.display()
                );
            }
            eprintln!(
                "provaneo-recorder: bundle {} version {} loaded, {} policies, {}",
                bundle.id,
                bundle.version,
                bundle.policy_count(),
                bundle.digest
            );
            Ok((Some(Engine::new(bundle)), None))
        }
        Err(e) if config.policy.mode == recorder_core::config::PolicyMode::Enforced => Err(
            format!("{e}\nEnforced mode cannot start without its rules."),
        ),
        Err(e) => {
            eprintln!("provaneo-recorder: {e}");
            eprintln!(
                "provaneo-recorder: recording continues in observed mode and every receipt \
                 will say the rules could not be read."
            );
            Ok((None, Some(unevaluated("bundle_unreadable"))))
        }
    }
}

/// What every receipt says when the rules could not be used at all. Never an allow: the
/// receipt says nobody decided, which is the only honest thing it can say.
fn unevaluated(reason: &str) -> Decision {
    Decision {
        decision: "not_evaluated".into(),
        reason: Some(reason.into()),
        bundle_id: String::new(),
        bundle_digest: String::new(),
        bundle_version: String::new(),
        matched: Vec::new(),
        engine: recorder_policy::engine_version(),
        evaluated_in_us: 0,
        obligations: Vec::new(),
    }
}

/// Reads every file the configuration names, in the same way a run would. Returns the
/// first thing a run would refuse to start without.
fn readable(config_path: &std::path::Path, config: &Config) -> Result<(), String> {
    config.selectors()?;
    recorder_core::sign::Key::load(config.signing_key()?, &config.key_id())?;
    let root = trust_root_path(config_path, config);
    let text = std::fs::read_to_string(&root).map_err(|e| {
        format!(
            "{}: {e}\nWithout the trust root nothing can check the signatures on the \
             receipts this configuration writes. `init` writes it; tenant.trust_root says \
             where it is.",
            root.display()
        )
    })?;
    receipt_core::keys::TrustRoot::from_json(&text)
        .map_err(|e| format!("{}: {e}", root.display()))?;
    for path in [
        config
            .ship
            .as_ref()
            .and_then(|ship| ship.token_file.as_ref()),
        config
            .telemetry
            .as_ref()
            .and_then(|telemetry| telemetry.otlp_token_file.as_ref()),
    ]
    .into_iter()
    .flatten()
    {
        std::fs::read_to_string(path).map_err(|e| {
            format!(
                "{}: {e}\nThis configuration names a token file that is not there, so the \
                 first attempt to send anything would fail.",
                path.display()
            )
        })?;
        if let Some(warning) = recorder_core::sign::readable_by_others(path) {
            eprintln!("{warning}");
        }
    }
    if config.policy.bundle.is_some() {
        engine_for(config)?;
    }
    Ok(())
}

/// Who signed this bundle, or why the signature cannot be relied on.
fn signed_by(
    dir: &std::path::Path,
    bundle: &Bundle,
    key_path: &std::path::Path,
) -> Result<String, String> {
    let text =
        std::fs::read_to_string(key_path).map_err(|e| format!("{}: {e}", key_path.display()))?;
    let jwk: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("{}: not a public key: {e}", key_path.display()))?;
    recorder_policy::signature::check(dir, bundle, &jwk)
}

/// Signs a bundle, so that a recorder can tell the rules their owner published from the
/// rules somebody with write access left in the directory.
fn policy_sign(
    dir: &std::path::Path,
    key_path: &std::path::Path,
    key_id: &str,
) -> Result<(), String> {
    let bundle = Bundle::load(dir)?;
    let key = recorder_core::sign::Key::load(key_path, key_id)?;
    let written = recorder_policy::signature::write(dir, &bundle, &key)?;
    println!("bundle    {} version {}", bundle.id, bundle.version);
    println!("digest    {}", bundle.digest);
    println!("signed    {} as {key_id}", written.display());
    println!(
        "\nPoint policy.public_key at the public half of that key. A recorder in enforced \
         mode will not start without it, and any change to the rules after this needs \
         signing again."
    );
    Ok(())
}

/// The test harness: a bundle, a set of captured actions, and the decision each one
/// gets. Deterministic, so a continuous integration job can diff this output and a
/// reviewer can see what a rule change did before it reaches anybody's traffic.
fn policy_harness(
    bundle_path: &std::path::Path,
    fixtures: Option<&std::path::Path>,
    estate: &str,
    bench: Option<u32>,
) -> Result<(), String> {
    let bundle = Bundle::load(bundle_path)?;
    println!("bundle    {} version {}", bundle.id, bundle.version);
    println!("digest    {}", bundle.digest);
    println!("policies  {}", bundle.policy_count());
    println!(
        "default   {}",
        match bundle.default {
            recorder_policy::bundle::Default_::Deny => "deny: an action no rule matched is refused",
            recorder_policy::bundle::Default_::NotEvaluated =>
                "not_evaluated: an action no rule matched is recorded as undecided",
        }
    );
    let problems = bundle.validate();
    if problems.is_empty() {
        println!("schema    the rules validate against the bundle's own schema");
    } else {
        println!("schema    {} problem(s)", problems.len());
        for problem in &problems {
            println!("          {problem}");
        }
    }

    let Some(fixtures) = fixtures else {
        return Ok(());
    };
    let text =
        std::fs::read_to_string(fixtures).map_err(|e| format!("{}: {e}", fixtures.display()))?;
    let entries = parse_capture(&text)?;
    let engine = Engine::new(bundle);
    let fallback = json!({ "type": "system" });

    println!();
    println!("{:<34}{:<24}MATCHED", "ACTION", "DECISION");
    for (n, entry) in entries.iter().enumerate() {
        let observed = match entry.observe(&Deployment {
            principal: &fallback,
            estate,
            // Rules are tried against the action a capture records, and a declared facet
            // is not part of that action. This path never reads a configuration.
            selectors: &[],
        }) {
            Ok(observed) => observed,
            Err(e) => {
                println!(
                    "{:<34}{:<24}{e}",
                    format!("entry {}", n + 1),
                    "not an action"
                );
                continue;
            }
        };
        let decision = engine.evaluate(&observed);
        let tool = observed.action["tool"].as_str().unwrap_or("?").to_string();
        let matched = if decision.matched.is_empty() {
            decision.reason.clone().unwrap_or_else(|| "none".into())
        } else {
            decision.matched.join(", ")
        };
        let obligations = if decision.obligations.is_empty() {
            String::new()
        } else {
            format!("  obligations: {}", decision.obligations.join(", "))
        };
        println!(
            "{:<34}{:<24}{matched}{obligations}",
            truncate(&tool, 32),
            decision.decision
        );
    }
    if let Some(rounds) = bench {
        benchmark(&engine, &entries, estate, rounds)?;
    }

    println!();
    println!(
        "Decisions are the bundle's, evaluated by {}. This output states what the rules \
         returned, not whether any action was a good idea.",
        recorder_policy::engine_version()
    );
    Ok(())
}

/// The number a platform engineer asks for before they will put anything in their path.
/// Measured here, in the repository, on their hardware, over their own bundle.
fn benchmark(engine: &Engine, entries: &[Entry], estate: &str, rounds: u32) -> Result<(), String> {
    let fallback = json!({ "type": "system" });
    let observed: Vec<recorder_core::Observed> = entries
        .iter()
        .filter_map(|entry| {
            entry
                .observe(&Deployment {
                    principal: &fallback,
                    estate,
                    selectors: &[],
                })
                .ok()
        })
        .collect();
    if observed.is_empty() {
        return Err("no actions to measure".into());
    }

    // One pass that is thrown away, so the figures are not the cost of warming caches.
    for action in &observed {
        engine.evaluate(action);
    }

    let mut timings: Vec<u64> = Vec::with_capacity(rounds as usize * observed.len());
    for _ in 0..rounds {
        for action in &observed {
            let started = std::time::Instant::now();
            engine.evaluate(action);
            timings.push(started.elapsed().as_nanos() as u64);
        }
    }
    timings.sort_unstable();

    let at = |q: f64| timings[((timings.len() as f64 * q) as usize).min(timings.len() - 1)];
    println!();
    println!(
        "{} decisions over {} policies, in microseconds:",
        timings.len(),
        engine.bundle().policy_count()
    );
    println!("  median  {:.1}", at(0.50) as f64 / 1000.0);
    println!("  p95     {:.1}", at(0.95) as f64 / 1000.0);
    println!("  p99     {:.1}", at(0.99) as f64 / 1000.0);
    println!(
        "  slowest {:.1}",
        timings[timings.len() - 1] as f64 / 1000.0
    );
    Ok(())
}

fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        text.to_string()
    } else {
        text.chars().take(width - 1).chain("…".chars()).collect()
    }
}

/// The decision for one observed action: the engine's where there is one, and otherwise
/// the standing reason why there is not.
fn decide(
    engine: Option<&Engine>,
    fallback: Option<&Decision>,
    observed: &recorder_core::Observed,
) -> Option<Decision> {
    match engine {
        Some(engine) => Some(engine.evaluate(observed)),
        None => fallback.cloned(),
    }
}

/// A record that was deliberately not put to the rules, with the bundle still named so
/// that a reader can see which rules were loaded at the time.
fn undecided(
    engine: Option<&Engine>,
    fallback: Option<&Decision>,
    reason: &str,
) -> Option<Decision> {
    match engine {
        Some(engine) => Some(Decision {
            decision: "not_evaluated".into(),
            reason: Some(reason.to_string()),
            bundle_id: engine.bundle().id.clone(),
            bundle_digest: engine.bundle().digest.clone(),
            bundle_version: engine.bundle().version.clone(),
            matched: Vec::new(),
            engine: recorder_policy::engine_version(),
            evaluated_in_us: 0,
            obligations: Vec::new(),
        }),
        None => fallback.cloned(),
    }
}

/// One pass over the spool, or a pass every interval until the process is stopped.
fn ship(config: Config, follow: bool) -> Result<(), String> {
    let settings = ship_settings(&config)?;
    let interval =
        std::time::Duration::from_millis(config.ship.as_ref().expect("checked above").interval_ms);
    let timeout = config.ship.as_ref().expect("checked above").timeout_ms;
    let mut shipper = Shipper::new(
        settings,
        &config.spool.path,
        Http {
            timeout_ms: timeout,
        },
    )?;

    loop {
        let pass = shipper.ship(&mut |wait| std::thread::sleep(wait))?;
        if pass.receipts > 0 || pass.duplicates > 0 {
            eprintln!(
                "provaneo-recorder: shipped {} receipt{} in {} batch{}, {} already held by \
                 ingest. {} shipped in total.",
                pass.receipts,
                plural(pass.receipts),
                pass.batches,
                if pass.batches == 1 { "" } else { "es" },
                pass.duplicates,
                shipper.cursor().shipped
            );
        }
        if pass.refused {
            return Err("ingest refused a batch. Nothing was discarded.".into());
        }
        if !follow {
            if pass.receipts == 0 && pass.duplicates == 0 {
                eprintln!(
                    "provaneo-recorder: nothing to ship. {} receipts shipped in total.",
                    shipper.cursor().shipped
                );
            }
            return Ok(());
        }
        std::thread::sleep(interval);
    }
}

/// Anchoring, with everything that leaves printed before it leaves.
fn anchor(config: Config, dry_run: bool) -> Result<(), String> {
    let settings = config.anchor.clone().ok_or(
        "this configuration has no [anchor] section, so nothing is anchored and nothing          leaves this machine. Until a batch is witnessed, every check on these receipts is          a question about the key that signed them, and the holder of that key can answer          it either way. Add an [anchor] section to close that.",
    )?;

    let dir = recorder_anchor::folder(&config.spool.path);
    let state_path = dir.join("state.json");
    let mut state = recorder_anchor::State::load(&state_path, &settings.log)?;

    let waiting = recorder_anchor::unanchored(&config.spool.path, state.anchored_to)?;
    let batch = match recorder_anchor::next_batch(&waiting, &settings, state.anchored_to) {
        Ok(batch) => batch,
        Err(reason) => {
            eprintln!("provaneo-recorder: {reason}.");
            return Ok(());
        }
    };
    let request = batch.request(&settings.log);

    eprintln!(
        "provaneo-recorder: {} receipt{} to anchor, sequence {} to {}.",
        batch.receipts.len(),
        plural(batch.receipts.len() as u64),
        batch.sequence_from,
        batch.sequence_to
    );
    eprintln!();
    eprintln!(
        "This is everything that would be sent to {}:",
        settings.witness
    );
    eprintln!();
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&request).expect("a request serialises")
    );
    eprintln!();
    eprintln!(
        "The root is a hash of the {} receipts in the batch. No receipt, no tool name, no \
         argument and nobody's name is in that request, and there is no code in this \
         command that reads one.",
        batch.receipts.len()
    );

    if dry_run {
        eprintln!();
        eprintln!("Nothing was sent: this was a dry run.");
        return Ok(());
    }

    let token = recorder_anchor::witness::token(settings.token_file.as_deref())?;
    let outcome = recorder_anchor::witness::Submit::submit(
        &recorder_anchor::witness::Http {
            timeout_ms: settings.timeout_ms,
        },
        &settings.witness,
        token.as_deref(),
        &request,
    );

    match outcome {
        recorder_anchor::witness::Outcome::Witnessed { checkpoint, repeat } => {
            let written =
                recorder_anchor::apply(&config.spool.path, &mut state, &batch, &checkpoint)?;
            eprintln!();
            if repeat {
                eprintln!(
                    "The witness already held this batch, from an earlier attempt that did \
                     not get its answer back."
                );
            }
            eprintln!(
                "Witnessed as {} at {}, signed by {}.",
                checkpoint.checkpoint_id, checkpoint.timestamp, checkpoint.signature.key_id
            );
            eprintln!();
            eprintln!("  checkpoint  {}", written.checkpoint_path.display());
            eprintln!("  receipts    {}", written.receipts_path.display());
            eprintln!();
            eprintln!(
                "Those receipts now carry an anchor. Change one of them and it stops \
                 matching the root the witness signed, whoever holds the signing key."
            );
            Ok(())
        }
        recorder_anchor::witness::Outcome::Conflict {
            message,
            held,
            body,
        } => {
            eprintln!();
            eprintln!("The witness refused this batch: {message}.");
            if let Some(held) = held {
                eprintln!();
                eprintln!("  witnessed  {} as {}", held.root, held.checkpoint_id);
                eprintln!("             at {}", held.timestamp);
                eprintln!("  offered    {}", batch.root);
                eprintln!();
                eprintln!(
                    "A receipt in sequence {} to {} is not the one that was anchored. Nothing \
                     here says which, or who changed it: check each receipt against {} with \
                     `provaneo-recorder verify`.",
                    held.sequence_from, held.sequence_to, held.checkpoint_id
                );
            } else if let Some(expected) =
                body.get("expected_sequence_from").and_then(|v| v.as_i64())
            {
                eprintln!();
                eprintln!(
                    "The witness covers this history up to sequence {}, and a batch has to \
                     start at {}. The anchor state in {} disagrees with what the witness \
                     holds, which happens when a spool is restored from a copy.",
                    expected - 1,
                    expected,
                    state_path.display()
                );
            }
            Err(WITNESS_REFUSED.into())
        }
        recorder_anchor::witness::Outcome::Refused(reason) => {
            Err(format!("the witness refused: {reason}"))
        }
        recorder_anchor::witness::Outcome::Retry(reason) => Err(format!(
            "the witness could not be reached: {reason}. Nothing was recorded as anchored, \
             so running this again sends the same batch."
        )),
    }
}

fn ship_settings(config: &Config) -> Result<Settings, String> {
    let ship = config.ship.as_ref().ok_or(
        "this configuration has no [ship] section, so receipts stay on this machine. \
         Add one to ship them.",
    )?;
    Ok(Settings {
        endpoint: ship.endpoint.clone(),
        token_file: ship.token_file.clone(),
        token_endpoint: ship.token_endpoint.clone(),
        tenant: config.tenant.id.clone(),
        batch_max_receipts: ship.batch_max_receipts,
        batch_max_bytes: ship.batch_max_bytes,
        backoff_initial_ms: ship.backoff_initial_ms,
        backoff_max_ms: ship.backoff_max_ms,
    })
}

/// What the operator typed for the gateway, kept together so the dispatch stays legible.
struct GatewayArgs {
    listen: String,
    upstream: String,
    principal_header: Option<String>,
    caller_header: Option<String>,
    caller_name: Option<String>,
    max_body_bytes: usize,
    timeout_ms: u64,
    card_refresh_secs: u64,
    switch_listen: Option<String>,
    switch_token_file: Option<PathBuf>,
    switch_list: Option<PathBuf>,
    dry_run: bool,
    quiet: bool,
}

/// What the gateway needs from the recorder: the rules, and somewhere to put what it saw.
///
/// The decision is made here, in the path of the call, because a decision that arrives
/// after the call has gone cannot be acted on. The receipt is written somewhere else, off
/// the path, because a receipt that the caller waits for makes a slow disk into a slow
/// agent.
struct GatewayHooks {
    engine: Option<Engine>,
    fallback: Option<Decision>,
    tx: SyncSender<Observation>,
    overflow: Overflow,
    behind: Arc<AtomicU64>,
    stopped: Arc<AtomicBool>,
    watching: Arc<Watching>,
}

impl recorder_gateway::Hooks for GatewayHooks {
    fn decide(&self, observed: &Observed) -> Option<Decision> {
        decide(self.engine.as_ref(), self.fallback.as_ref(), observed)
    }

    fn recording_stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }

    /// Which rules would have decided. A receipt for a call the rules never saw still
    /// names them, so a reader can tell "no rules were configured" from "these rules
    /// were loaded and this call never reached them".
    fn bundle(&self) -> Option<(String, String, String)> {
        let bundle = self.engine.as_ref()?.bundle();
        Some((
            bundle.id.clone(),
            bundle.digest.clone(),
            bundle.version.clone(),
        ))
    }

    fn record(&self, observation: Observation) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        // try_send, never send: see the same decision in the tap. An observation that
        // cannot be handed over is dropped and counted, because it holds no sequence
        // number and so leaves no mark of its own in the chain.
        if let Err(TrySendError::Full(_)) = self.tx.try_send(observation) {
            self.watching.lost_before_recording();
            let n = self.behind.fetch_add(1, Ordering::Relaxed) + 1;
            if self.overflow == Overflow::Stop {
                self.stopped.store(true, Ordering::Relaxed);
                eprintln!(
                    "provaneo-recorder: the writer cannot keep up and overflow is `stop`, so \
                     recording has stopped. This shape stands in the path of the traffic, so \
                     it is refusing calls rather than letting them past unrecorded. Restart \
                     it once the spool has been shipped or moved aside."
                );
            } else if n == 1 {
                eprintln!(
                    "provaneo-recorder: the writer cannot keep up. Observations are being \
                     dropped before they reach the chain, so they leave no sequence number \
                     behind. This is what anchoring exists for."
                );
            }
        }
    }

    fn note(&self, note: &str) {
        eprintln!("provaneo-recorder: {note}");
    }
}

fn gateway(config: Config, args: GatewayArgs) -> Result<(), String> {
    if config.recorder.shape != Shape::Gateway && config.recorder.shape != Shape::Sidecar {
        return Err(format!(
            "this configuration is for the {:?} shape, and `gateway` stands in the path of \
             traffic. Set shape = \"gateway\" (many callers) or \"sidecar\" (one), which is \
             also what lets this configuration choose fail_closed and enforced policy.",
            config.recorder.shape
        ));
    }
    let listen: std::net::SocketAddr = args
        .listen
        .parse()
        .map_err(|e| format!("--listen {}: {e}", args.listen))?;
    let upstream: hyper::Uri = args
        .upstream
        .parse()
        .map_err(|e| format!("--upstream {}: {e}", args.upstream))?;
    if upstream.authority().is_none() {
        return Err(format!(
            "--upstream {} has no host. It is the address of the agent being called, such \
             as https://invoice-agent.internal or http://127.0.0.1:41241/a2a.",
            args.upstream
        ));
    }
    match upstream.scheme_str() {
        Some("http") | Some("https") => {}
        _ => {
            return Err(format!(
                "--upstream {} must start with http:// or https://",
                args.upstream
            ))
        }
    }

    let (engine, fallback) = engine_for(&config)?;
    let mut chain = Chain::open(&config)?;
    let dry_run = args.dry_run;
    let quiet = args.quiet;

    let shape = format!("{:?}", config.recorder.shape).to_lowercase();
    let watching = Arc::new(Watching::start(&config, &shape)?);
    let writing_watch = Arc::clone(&watching);

    if dry_run {
        eprintln!("provaneo-recorder: dry run. Receipts are printed and nothing is written.");
    } else {
        configuration_receipt(
            &mut chain,
            &config,
            &[args.listen.clone(), args.upstream.clone()],
            engine.as_ref(),
            fallback.as_ref(),
            &watching,
        )?;
    }

    let (tx, rx) = sync_channel::<Observation>(QUEUE);
    let writer = thread::spawn(move || {
        let mut gaps = 0u64;
        let mut missing: Option<(u64, u64)> = None;
        for observation in rx {
            if dry_run {
                eprintln!(
                    "{}",
                    serde_json::to_string_pretty(
                        &chain.preview(&observation.observed, observation.decision.as_ref())
                    )
                    .expect("a receipt serialises")
                );
                continue;
            }
            match chain.record(&observation.observed, observation.decision.as_ref()) {
                Ok(recorded) => match recorded.wrote {
                    Wrote::Appended => {
                        writing_watch.recorded(&recorded);
                        if !quiet {
                            eprintln!(
                                "provaneo-recorder: receipt {} sequence {} {}",
                                recorded.receipt["receipt_id"].as_str().unwrap_or("?"),
                                recorded.sequence,
                                recorded.digest
                            );
                        }
                    }
                    Wrote::Dropped(policy) => {
                        writing_watch.dropped();
                        gaps += 1;
                        missing = Some(match missing {
                            None => (recorded.sequence, recorded.sequence),
                            Some((first, last)) => {
                                (first.min(recorded.sequence), last.max(recorded.sequence))
                            }
                        });
                        eprintln!(
                            "provaneo-recorder: spool full. The receipt at sequence {} was \
                             dropped, because you chose {}, so it is missing from the spool.",
                            recorded.sequence,
                            chosen(policy)
                        );
                    }
                },
                Err(e) => eprintln!("provaneo-recorder: receipt not written: {e}"),
            }
        }
        if let Some((first, last)) = missing {
            report_missing(first, last, gaps);
        }
        chain
    });

    let behind = Arc::new(AtomicU64::new(0));
    let hooks: Arc<dyn recorder_gateway::Hooks> = Arc::new(GatewayHooks {
        engine,
        fallback,
        tx,
        overflow: config.overflow(),
        behind: Arc::clone(&behind),
        stopped: Arc::new(AtomicBool::new(false)),
        watching: Arc::clone(&watching),
    });

    let switch_list = args
        .switch_list
        .clone()
        .unwrap_or_else(|| switch_list_beside(&config.spool.path));
    let revocations = Arc::new(recorder_gateway::revocations::Revocations::open(
        &switch_list,
    )?);
    let already = revocations.revoked_agents();
    if !already.is_empty() {
        eprintln!(
            "provaneo-recorder: {} agent{} switched off at this gateway from an earlier run: {}",
            already.len(),
            plural(already.len() as u64),
            already.join(", ")
        );
    }
    let admin = switch_interface(&args, &switch_list)?;

    let settings = recorder_gateway::Settings {
        listen,
        upstream,
        estate: config.recorder.estate.clone(),
        run_id: format!("ses_{}", ulid::new(time::now_ms())),
        principal: principal(&config),
        principal_header: args.principal_header,
        caller_header: args.caller_header,
        caller_name: args.caller_name,
        enforce: config.policy.mode == recorder_core::config::PolicyMode::Enforced,
        fail_closed: config.fail_mode() == FailMode::FailClosed,
        max_body_bytes: args.max_body_bytes,
        upstream_timeout_ms: args.timeout_ms,
        card_refresh_secs: args.card_refresh_secs,
        selectors: config.selectors()?,
        revocations,
        admin,
    };

    let counters = recorder_gateway::serve(settings, Arc::clone(&hooks))?;
    // The last sender goes with the hooks, and the writer stops when it does.
    drop(hooks);
    let chain = writer.join().map_err(|_| "the writer thread failed")?;

    let count = |n: &AtomicU64| n.load(Ordering::Relaxed);
    eprintln!(
        "provaneo-recorder: {} request{} forwarded, {} recorded, {} not an action.",
        count(&counters.forwarded),
        plural(count(&counters.forwarded)),
        count(&counters.observed),
        count(&counters.passed_through),
    );
    if count(&counters.refused) > 0 {
        eprintln!(
            "provaneo-recorder: {} call{} were refused by your own rules and never reached \
             the system being called.",
            count(&counters.refused),
            plural(count(&counters.refused)),
        );
    }
    if count(&counters.above_cap) > 0 {
        eprintln!(
            "provaneo-recorder: {} call{} had a body larger than --max-body-bytes. They were \
             forwarded in full, and what the gateway could not read is not in the record.",
            count(&counters.above_cap),
            plural(count(&counters.above_cap)),
        );
    }
    if count(&counters.unreachable) > 0 {
        eprintln!(
            "provaneo-recorder: the system being called could not be reached {} time{}.",
            count(&counters.unreachable),
            plural(count(&counters.unreachable)),
        );
    }
    if !dry_run {
        eprintln!(
            "provaneo-recorder: {} receipt{} written, {} dropped, head {}",
            chain.spool().written(),
            plural(chain.spool().written()),
            chain.spool().dropped(),
            chain.head()
        );
        let behind = behind.load(Ordering::Relaxed);
        if behind > 0 {
            eprintln!(
                "provaneo-recorder: {behind} observation(s) never reached the chain, because \
                 the writer could not keep up. They hold no sequence number, so the chain \
                 cannot show them."
            );
        }
    }
    Ok(())
}

/// Where the list of switched-off agents lives when the operator did not say.
///
/// Beside the spool, because the spool is the one directory a gateway already has to be
/// able to write, and a switch whose list cannot be written is a switch that forgets.
fn switch_list_beside(spool: &std::path::Path) -> PathBuf {
    spool
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("revocations.json")
}

/// Reads what the operator asked for, and refuses the halves of an answer.
///
/// A switch interface with no token would let anything that can reach the port switch an
/// agent off, so the token is required rather than optional, and a token with nowhere to
/// listen is a configuration somebody has half finished.
fn switch_interface(
    args: &GatewayArgs,
    list: &std::path::Path,
) -> Result<Option<recorder_gateway::admin::Admin>, String> {
    match (&args.switch_listen, &args.switch_token_file) {
        (None, None) => Ok(None),
        (Some(_), None) => Err(
            "--switch-listen needs --switch-token-file. A switch interface \
                                with no token would let anything that can reach the port switch \
                                an agent off."
                .into(),
        ),
        (None, Some(_)) => Err("--switch-token-file without --switch-listen does nothing, \
                                because the switch interface is not listening."
            .into()),
        (Some(listen), Some(file)) => {
            let token = std::fs::read_to_string(file)
                .map_err(|e| format!("{}: {e}", file.display()))?
                .trim()
                .to_string();
            if token.len() < 32 {
                return Err(format!(
                    "{} holds {} characters. The switch interface token is at least 32, because \
                     it is the only thing between a port and every agent this gateway forwards \
                     for.",
                    file.display(),
                    token.len()
                ));
            }
            let listen: std::net::SocketAddr = listen
                .parse()
                .map_err(|e| format!("--switch-listen {listen}: {e}"))?;
            eprintln!(
                "provaneo-recorder: the switch interface will listen on http://{listen} and keep \
                 its list in {}.",
                list.display()
            );
            Ok(Some(recorder_gateway::admin::Admin { listen, token }))
        }
    }
}

/// The five things an operator does with the switch. Separate verbs rather than flags,
/// because `--execute` on a preview is one keystroke away from the thing it prevents.
#[cfg(feature = "switch")]
#[derive(Subcommand)]
enum SwitchCommand {
    /// Show what switching this agent off would do, and run nothing.
    Off {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// The agent, by the identifier your receipts name it with.
        #[arg(long)]
        target: String,
        /// Why. Required, free text, and kept in the receipt.
        #[arg(long)]
        reason: String,
    },
    /// Show what putting this agent's access back would do, and run nothing.
    On {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        #[arg(long)]
        target: String,
        #[arg(long)]
        reason: String,
    },
    /// Carry out a preview. Needs the target's name typed out.
    Run {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// The preview's identifier, as `switch off` printed it.
        #[arg(long)]
        plan: String,
        /// The target's name, typed out. Nothing runs without it.
        #[arg(long)]
        confirm: String,
    },
    /// Wait for plans somebody promoted, and carry them out.
    ///
    /// It decides nothing: the key it presents can read a plan and report a step, and
    /// cannot request, compile, sign or promote one.
    Follow {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        /// Ask once and stop, rather than waiting. For a first run, when the question is
        /// whether this machine can reach the control plane at all.
        #[arg(long)]
        once: bool,
    },
    /// What a run did, step by step.
    Show {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        #[arg(long)]
        plan: String,
    },
    /// Print the `[switch]` block a runner needs, from the type that reads it.
    Config {
        /// Print it with the version that printed it, the sentence that goes with it and
        /// the parts to check a rendering against, which is what a site publishes.
        #[arg(long)]
        json: bool,
    },
    /// What this build can reach in each connected system, and what it cannot.
    Systems {
        /// Print the capability documents themselves, which is what the hosted service
        /// and the website read.
        #[arg(long)]
        json: bool,
    },
    /// Stop the stages that have not begun. Nothing already done is put back.
    Stop {
        /// The configuration, which names where plans come from and which systems this
        /// runner holds credentials for.
        #[arg(long, default_value = "recorder.toml")]
        config: PathBuf,
        #[arg(long)]
        plan: String,
    },
}
