//! What a connector is, and the one thing the plan compiler knows about an estate.
//!
//! A connector has two halves on purpose. The half in this repository knows which calls
//! withdraw access in one estate and how to read that estate back. The half that holds
//! the credential is an `EstateClient`, supplied by whoever runs the executor. The
//! control plane holds neither, which is what makes "we take no custody of a long-lived
//! estate credential" a fact about the code rather than a sentence in a contract.

use crate::step::{Detail, Outcome, ProbeOutcome, Reason, StepRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Whether a customer can connect this estate today.
///
/// `ComingSoon` is visible everywhere and connectable nowhere. The compiler refuses to
/// put it in a plan, so nobody can read a step and believe an estate was reached that
/// was never built against a live account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    ComingSoon,
    Available,
}

/// `connector-capability/v1`. The compiler never imports connector code; it reads this.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Declaration {
    pub schema: String,
    pub connector: String,
    pub estate: String,
    /// What this system is called to somebody who does not work here. A console shows it
    /// where the estate id would otherwise stand. It lives in the declaration, with
    /// everything else a surface says about a connector, so that there is one copy of it:
    /// a name map in a front end is a second source of truth, and those go stale here.
    pub display_name: String,
    pub status: Status,
    pub actions: Vec<ActionDeclaration>,
    #[serde(default)]
    pub restore: Vec<String>,
}

/// How we know a permission is needed. Kept per permission rather than per connector,
/// because one connector holds both: Slack's token revocation was run against a real
/// workspace while its org administrator methods were not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Established {
    /// A real run against a real account of that kind held this. It can be WIDER than the
    /// least that would work, and nothing here claims it is the minimum.
    LiveRun,
    /// Read off the vendor's reference and never exercised by us.
    VendorDocumentation,
}

/// One permission the far end has to grant, in the vendor's own words.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Needed {
    /// Exactly as the vendor spells it. Never a paraphrase: an administrator searches for
    /// this string in their own console, and a tidied version finds nothing.
    pub permission: String,
    /// What this action does with it. A permission list with no reason reads as a demand.
    pub why: String,
    /// How we know, which is not the same question as what is needed.
    pub established: Established,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionDeclaration {
    pub action: String,
    pub stage: u8,
    pub params: Vec<String>,
    /// The compensating action, or `None`. A `None` is a promise of a different kind,
    /// and the compiler refuses to plan it unless the tenant has accepted it in writing.
    pub compensation: Option<String>,
    pub probe: Option<String>,
    /// The honest sentence for this action, in plain words. It says what the action does
    /// not reach as plainly as what it does, and it travels into the receipt.
    pub reach: String,
    /// What the far end has to let this action do. Empty says this connector has not
    /// declared it, never that nothing is needed.
    #[serde(default)]
    pub needs: Vec<Needed>,
}

impl Declaration {
    pub const SCHEMA: &'static str = "connector-capability/v1";

    pub fn action(&self, name: &str) -> Option<&ActionDeclaration> {
        self.actions.iter().find(|a| a.action == name)
    }

    /// Every rule the contract states about a declaration, checked here so that a
    /// connector cannot ship a declaration the compiler would later choke on.
    pub fn check(&self) -> Result<(), String> {
        if self.schema != Self::SCHEMA {
            return Err(format!("schema is {}, not {}", self.schema, Self::SCHEMA));
        }
        if !self
            .connector
            .split_once('/')
            .is_some_and(|(name, v)| !name.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
        {
            return Err(format!("connector is not name/version: {}", self.connector));
        }
        if self.display_name.trim().is_empty() {
            return Err("a connector says what it is called to somebody outside".into());
        }
        if self.actions.is_empty() {
            return Err("a connector declares at least one action".into());
        }
        for a in &self.actions {
            if !(1..=5).contains(&a.stage) {
                return Err(format!("{}: stage {} is not 1 to 5", a.action, a.stage));
            }
            if a.reach.trim().is_empty() {
                return Err(format!(
                    "{}: reach is the honest sentence and is required",
                    a.action
                ));
            }
            if self.status == Status::Available && a.needs.is_empty() {
                // A CONNECTOR THAT IS CONNECTABLE TODAY HAS TO SAY WHAT IT ASKS FOR. The
                // permission sets used to live in a code comment and a reach page, so the
                // console could only have shown a hand-written copy of them, which is the
                // mirror that goes stale. A read declares what it needs too: an operator
                // whose read-back comes back unavailable is usually missing exactly that.
                return Err(format!(
                    "{}: an available connector declares what the far end has to let it do",
                    a.action
                ));
            }
            for needed in &a.needs {
                if needed.permission.trim().is_empty() || needed.why.trim().is_empty() {
                    return Err(format!(
                        "{}: a needed permission carries the vendor's own string and a reason",
                        a.action
                    ));
                }
            }
            for named in [&a.compensation, &a.probe].into_iter().flatten() {
                if self.action(named).is_none() && !self.is_read_only(named) {
                    return Err(format!(
                        "{}: names {named}, which is not declared",
                        a.action
                    ));
                }
            }
        }
        Ok(())
    }

    /// A probe action is a read and is not itself planned in stages 1 to 4, so it may be
    /// named without being declared as an action of its own.
    fn is_read_only(&self, name: &str) -> bool {
        self.actions
            .iter()
            .any(|a| a.probe.as_deref() == Some(name))
    }
}

/// One call to an estate's API. The client adds the credential and the host; a connector
/// never sees either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EstateRequest {
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub query: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    /// Which of the estate's credentials this call needs, by the name the connector and
    /// the settings file agree on. `None` means the estate has one credential and this
    /// is it. GitHub needs two (the app's own key and an installation token, which reach
    /// different halves of the API) and Slack needs several, so a connector that holds
    /// no credential still has to say which one a call is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

impl EstateRequest {
    pub fn new(method: &str, path: impl Into<String>) -> Self {
        Self {
            method: method.to_string(),
            path: path.into(),
            query: Map::new(),
            body: None,
            credential: None,
        }
    }
    pub fn with_query(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.query.insert(key.to_string(), value.into());
        self
    }
    pub fn with_body(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
    pub fn with_credential(mut self, credential: &str) -> Self {
        self.credential = Some(credential.to_string());
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EstateResponse {
    pub status: u16,
    #[serde(default)]
    pub body: Value,
    /// Only the headers a connector acts on, which today is the one that says how long
    /// to wait.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl EstateResponse {
    pub fn ok(body: Value) -> Self {
        Self {
            status: 200,
            body,
            retry_after_ms: None,
        }
    }
}

/// The half that holds the credential. Implemented once over HTTP for real use, and once
/// over recorded exchanges for the conformance suite, which is why every connector in the
/// product is tested against the same six cases without an account anywhere.
pub trait EstateClient: Send + Sync {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable>;
}

/// The estate could not be asked. Distinct from the estate refusing, which is an answer.
///
/// `reason` is `EstateUnreachable` for everything that is actually an outage, and
/// `NoCredential` where the runner was never given the credential the call names. The
/// two read very differently to whoever is holding the incident: one says try again, the
/// other says nobody can try until the runner is set up. Reported by the GitHub and Slack
/// thread, 25 December, which found that a missing credential came out of the executor as
/// an outage.
#[derive(Debug, Clone)]
pub struct Unreachable {
    pub message: String,
    pub reason: Reason,
}

impl Unreachable {
    /// The estate could not be reached: a refused connection, a timeout, a bad answer.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            reason: Reason::EstateUnreachable,
        }
    }

    /// The runner holds no credential by this name. Configuration, not an outage, and the
    /// step result says so rather than sending somebody to look at the estate.
    pub fn no_credential(credential: &str) -> Self {
        Self {
            message: format!(
                "configuration, not an outage: this runner holds no credential named {credential}"
            ),
            reason: Reason::NoCredential,
        }
    }

    pub fn outcome(&self) -> Outcome {
        Outcome::failed(self.reason, Detail::message(self.message.clone()))
    }
}

/// What `crates/switch` calls. A connector is stateless: everything it needs is in the
/// request and the client.
pub trait Connector: Send + Sync {
    fn declaration(&self) -> Declaration;

    /// Withdraw access. Must be safe to call twice with the same idempotency key.
    fn execute(&self, client: &dyn EstateClient, request: &StepRequest) -> Outcome;

    /// Put back what `execute` took away, for the one step that failed. A connector that
    /// declared no compensation for the action returns `None`.
    fn compensate(&self, client: &dyn EstateClient, request: &StepRequest) -> Option<Outcome>;

    /// Read the estate back. Answers for the estate as a whole, in stage 5.
    fn probe(&self, client: &dyn EstateClient, request: &StepRequest) -> ProbeOutcome;
}

/// Maps an HTTP status onto the fixed vocabulary. Every connector routes through this so
/// that a 429 means the same thing in six estates.
pub fn classify(status: u16, retry_after_ms: Option<u64>) -> Option<Outcome> {
    let detail = Detail::code(status);
    let outcome = match status {
        200..=299 => return None,
        401 | 403 => Outcome::failed(Reason::NotPermitted, detail),
        404 => Outcome::skipped(Reason::TargetAbsent, detail),
        409 => Outcome::failed(Reason::Conflict, detail),
        429 => {
            let mut detail = detail;
            if let Some(ms) = retry_after_ms {
                detail = detail.with_retry_after_ms(ms);
            }
            Outcome::failed(Reason::RateLimited, detail)
        }
        400 | 422 => Outcome::failed(Reason::InvalidRequest, detail),
        500..=599 => Outcome::failed(Reason::EstateUnreachable, detail),
        _ => Outcome::failed(Reason::Internal, detail),
    };
    Some(outcome)
}
