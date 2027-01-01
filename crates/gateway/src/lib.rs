//! The gateway shape: the recorder stands in the path of agent-to-agent traffic.
//!
//! The tap watches one agent talk to one tool over a pipe it can sit inside. A2A runs
//! over HTTP between two services, so there is no pipe to sit inside: to see a handover
//! live, something has to be the address the caller sends to. That is this crate.
//!
//! Standing in the path is a different promise from watching beside it, and the
//! difference is written into the product rather than into the marketing:
//!
//! 1. A gateway CAN refuse a call, so it is the shape where `fail_closed` and enforced
//!    policy mean something. The tap refuses both, because a tap that claimed to stop an
//!    action would be recording a stop that never happened.
//! 2. A gateway can also BREAK what it watches. Every byte is forwarded as it arrives,
//!    a streamed answer is passed on frame by frame and never held, and recording runs
//!    on its own thread behind a bounded queue, so a slow disk can never become a slow
//!    agent. What recording cannot keep up with is dropped and counted, never buffered
//!    without a ceiling.
//! 3. A gateway sees many callers, so the person a call is made for is declared per
//!    request rather than once per run. It is declared, not authenticated: A2A carries
//!    no human identity, and the record says where the name came from.
//!
//! What this gateway does not do, said plainly because a gap stated is not a gap
//! discovered: it speaks the two HTTP bindings, JSON-RPC and HTTP+JSON, and not gRPC; it
//! listens on plain HTTP and expects TLS to be terminated in front of it; and it records
//! sends, because reading a task's state is somebody asking how an action went rather
//! than an action.

pub mod admin;
pub mod binding;
pub mod card;
pub mod mcp;
mod proxy;
pub mod revocations;
pub mod sse;

use bytes::Bytes;
use http_body_util::{combinators::BoxBody, BodyExt, Empty, Full};
use hyper::Uri;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use recorder_core::record::{Decision, Observed};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

/// The body type that travels through the gateway in both directions.
pub(crate) type Body = BoxBody<Bytes, hyper::Error>;
pub(crate) type Client =
    hyper_util::client::legacy::Client<hyper_rustls::HttpsConnector<HttpConnector>, Body>;

pub(crate) fn empty() -> Body {
    Empty::<Bytes>::new()
        .map_err(|never| match never {})
        .boxed()
}

pub(crate) fn full(bytes: Bytes) -> Body {
    Full::new(bytes).map_err(|never| match never {}).boxed()
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub listen: SocketAddr,
    /// The agent being called. Its scheme and host are where traffic goes; a path on it
    /// is used as a prefix in front of the caller's own path.
    pub upstream: Uri,
    pub estate: String,
    /// This run's own session grouping, used in a receipt where the protocol itself has
    /// no session to name. MCP had sessions until revision 2026-07-28 removed them.
    pub run_id: String,
    /// The principal from the configuration, used for a request that does not declare
    /// one of its own.
    pub principal: Value,
    /// The header that names who a call is made for, where the operator has one. Unset,
    /// every receipt carries the configured principal.
    pub principal_header: Option<String>,
    /// The header that names the calling agent, for a gateway in front of many callers.
    pub caller_header: Option<String>,
    /// The calling agent's name where there is only one, as in the sidecar shape.
    pub caller_name: Option<String>,
    /// Whether a deny is acted on. True only when the configuration says enforced, which
    /// also requires a policy bundle.
    pub enforce: bool,
    /// Whether a call proceeds when the rules cannot be evaluated at all.
    pub fail_closed: bool,
    /// How much of a body is read in order to record it. Rules cannot be evaluated for a
    /// body above this, so the fail mode decides whether the call is refused or
    /// forwarded, and either way it is recorded as one the gateway could not read.
    pub max_body_bytes: usize,
    pub upstream_timeout_ms: u64,
    /// How often the called agent's card is fetched again. 0 fetches it once.
    pub card_refresh_secs: u64,
    /// The facets the customer declared about their own arguments. Empty unless they
    /// declared some.
    pub selectors: Vec<recorder_core::selectors::Selector>,
    /// The agents this gateway is refusing, and where that list is kept. Shared with the
    /// switch interface, which is the only thing that changes it.
    pub revocations: Arc<revocations::Revocations>,
    /// The switch interface, where the operator has turned it on. Unset, this gateway
    /// records and enforces rules but cannot be switched off from the outside.
    pub admin: Option<admin::Admin>,
}

/// A finished observation on its way to the chain.
pub struct Observation {
    pub observed: Observed,
    pub decision: Option<Decision>,
}

/// What the gateway needs from the recorder around it. The gateway knows how to read
/// A2A; it knows nothing about keys, spools or policy bundles.
pub trait Hooks: Send + Sync + 'static {
    /// Put an action to the customer's rules, before it is forwarded. `None` means no
    /// engine is configured, which is not an allow: the receipt says not_evaluated.
    fn decide(&self, observed: &Observed) -> Option<Decision>;
    /// Hand over a finished observation. This must not block the caller: the recorder
    /// drops and counts rather than make the agent wait.
    fn record(&self, observation: Observation);
    /// Something the operator should read, in one line.
    fn note(&self, note: &str);
    /// Whether recording has stopped for good, which only `overflow = "stop"` causes. A
    /// mediating shape stops forwarding when it can no longer record: that is what the
    /// operator chose that setting for, and the alternative is traffic going past with
    /// nothing written about it.
    fn recording_stopped(&self) -> bool {
        false
    }
    /// The rules this deployment would have put an action to: id, digest and version.
    /// Used where a receipt has to be written for a call the rules could not be
    /// evaluated for, so that it still says WHICH rules did not get to see it.
    fn bundle(&self) -> Option<(String, String, String)> {
        None
    }
}

#[derive(Debug, Default)]
pub struct Counters {
    /// Requests forwarded, recordable or not.
    pub forwarded: AtomicU64,
    /// Sends observed and handed to the recorder.
    pub observed: AtomicU64,
    /// Requests that were not a send: task reads, card fetches, everything else.
    pub passed_through: AtomicU64,
    /// Sends whose body was larger than the cap, so the gateway could not read them.
    pub above_cap: AtomicU64,
    /// Sends the gateway refused because the customer's own rules denied them.
    pub refused: AtomicU64,
    /// Calls the upstream agent could not be reached for.
    pub unreachable: AtomicU64,
    /// Requests refused because recording had stopped.
    pub refused_not_recording: AtomicU64,
    /// Calls refused because the agent making them has been switched off.
    pub refused_revoked: AtomicU64,
}

/// Run until the process is asked to stop. Returns what went past.
pub fn serve(settings: Settings, hooks: Arc<dyn Hooks>) -> Result<Arc<Counters>, String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("the async runtime would not start: {e}"))?;
    runtime.block_on(proxy::run(settings, hooks))
}

/// The TLS stack is built with the provider named here rather than with whichever one
/// happens to be the process default. Two providers can be present in one binary, and a
/// gateway that panicked on its first HTTPS call because of that would be a poor way to
/// find out.
pub(crate) fn client(timeout_ms: u64) -> Result<Client, String> {
    use hyper_rustls::ConfigBuilderExt;

    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| format!("the TLS provider would not start: {e}"))?
    .with_native_roots()
    .map_err(|e| format!("the system certificate store could not be read: {e}"))?
    .with_no_client_auth();

    let mut http = HttpConnector::new();
    // The same reason as on the listening side: a small frame must not wait for an
    // acknowledgement before it is sent on.
    http.set_nodelay(true);
    http.enforce_http(false);
    let https = hyper_rustls::HttpsConnectorBuilder::new()
        .with_tls_config(config)
        .https_or_http()
        .enable_http1()
        .wrap_connector(http);
    Ok(
        hyper_util::client::legacy::Client::builder(TokioExecutor::new())
            .pool_idle_timeout(std::time::Duration::from_millis(timeout_ms.max(1_000)))
            .build(https),
    )
}
