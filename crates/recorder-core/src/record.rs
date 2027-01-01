//! Assembling one receipt from one observation.
//!
//! The adapter produced the protocol-specific half: action, principal, agent,
//! invocation, outcome. This module adds the half that is the same for every protocol:
//! identity, time, the tenant, the policy decision and the chain position. It invents
//! nothing. A field the observation does not carry is absent, not guessed.

use crate::config::{Config, FailMode, PolicyMode};
use serde_json::{json, Map, Value};

/// What an adapter returns. Each member is a receipt object, ready to be placed.
#[derive(Debug, Clone)]
pub struct Observed {
    pub action: Value,
    pub principal: Value,
    pub agent: Value,
    pub invocation: Value,
    pub outcome: Value,
    /// True when this observation came from a capture rather than from traffic this
    /// recorder was in the path of. It decides whose owner the receipt may carry.
    pub replayed: bool,
    /// The owner a capture carried, on a replay. Never the local configuration's.
    pub owner: Option<Value>,
}

/// A decision, as the policy engine handed it over. The engine lives in its own crate,
/// so this is the whole of what the recorder knows about policy: a value, the rules that
/// produced it, and how long it took.
#[derive(Debug, Clone)]
pub struct Decision {
    /// Exactly four values: allow, deny, allow_with_obligations, not_evaluated.
    pub decision: String,
    pub reason: Option<String>,
    pub bundle_id: String,
    pub bundle_digest: String,
    pub bundle_version: String,
    pub matched: Vec<String>,
    pub engine: String,
    pub evaluated_in_us: u64,
    pub obligations: Vec<String>,
}

pub struct Recorder {
    tenant_id: String,
    estate: String,
    owner: Option<String>,
    policy_mode: PolicyMode,
    fail_mode: FailMode,
    bundle: Option<(String, String)>,
}

impl Recorder {
    pub fn new(config: &Config) -> Self {
        Self {
            tenant_id: config.tenant.id.clone(),
            estate: config.recorder.estate.clone(),
            owner: config.recorder.owner.clone(),
            policy_mode: config.policy.mode,
            fail_mode: config.fail_mode(),
            bundle: None,
        }
    }

    /// The body of a receipt: everything inside the canonical form. The signature and
    /// the anchor are added afterwards, by the chain and by the anchoring service.
    pub fn body(
        &self,
        observed: &Observed,
        receipt_id: &str,
        issued_at: &str,
        sequence: u64,
        prev_hash: &str,
        decision: Option<&Decision>,
    ) -> Value {
        let mut out = Map::new();
        out.insert("schema".into(), json!(receipt_core::receipt::SCHEMA));
        out.insert("receipt_id".into(), json!(receipt_id));
        out.insert("issued_at".into(), json!(issued_at));
        out.insert("tenant_id".into(), json!(self.tenant_id));
        out.insert("sequence".into(), json!(sequence));
        out.insert("prev_hash".into(), json!(prev_hash));
        out.insert("principal".into(), observed.principal.clone());
        out.insert("agent".into(), observed.agent.clone());
        out.insert("invocation".into(), observed.invocation.clone());
        out.insert("action".into(), observed.action.clone());
        out.insert("policy".into(), self.policy(decision));
        out.insert("outcome".into(), observed.outcome.clone());
        out.insert("estate".into(), json!(self.estate));
        // Who is answerable for the agent, where anybody has said. On live traffic that
        // is this machine's configuration. ON A REPLAY IT IS THE CAPTURE'S OWN, OR
        // NOTHING: a capture is somebody else's traffic, and an owner read from the file
        // on this machine would be a claim about their agent, signed by us. An absent
        // member is honest and a reader can see that nothing was declared.
        let owner = if observed.replayed {
            observed.owner.clone()
        } else {
            self.owner.as_ref().map(|owner| json!(owner))
        };
        if let Some(owner) = owner {
            out.insert("owner".into(), owner);
        }
        Value::Object(out)
    }

    /// With no engine attached, every decision is `not_evaluated` with the reason
    /// stated. There is no implicit allow in this product, and a recorder with no bundle
    /// has not allowed anything: it has watched.
    fn policy(&self, decision: Option<&Decision>) -> Value {
        if let Some(d) = decision {
            let mut policy = Map::new();
            // A decision made with no bundle loaded carries no bundle identifiers, and
            // an empty string in their place would be a lie with a shape.
            if !d.bundle_id.is_empty() {
                policy.insert("bundle_id".into(), json!(d.bundle_id));
                policy.insert("bundle_digest".into(), json!(d.bundle_digest));
                policy.insert("bundle_version".into(), json!(d.bundle_version));
            }
            policy.insert("decision".into(), json!(d.decision));
            policy.insert("matched".into(), json!(d.matched));
            policy.insert("engine".into(), json!(d.engine));
            policy.insert("evaluated_in_us".into(), json!(d.evaluated_in_us));
            policy.insert("mode".into(), json!(self.mode()));
            policy.insert("fail_mode".into(), json!(self.fail_mode_value()));
            if let Some(reason) = &d.reason {
                policy.insert("reason".into(), json!(reason));
            }
            if !d.obligations.is_empty() {
                policy.insert("obligations".into(), json!(d.obligations));
            }
            return Value::Object(policy);
        }
        self.unevaluated()
    }

    fn mode(&self) -> &'static str {
        match self.policy_mode {
            PolicyMode::Observed => "observed",
            PolicyMode::Enforced => "enforced",
        }
    }

    fn fail_mode_value(&self) -> &'static str {
        match self.fail_mode {
            FailMode::FailOpen => "open",
            FailMode::FailClosed => "closed",
        }
    }

    fn unevaluated(&self) -> Value {
        let mode = self.mode();
        let fail_mode = self.fail_mode_value();
        match &self.bundle {
            None => json!({
                "decision": "not_evaluated",
                "reason": "no_bundle_configured",
                "mode": mode,
                "fail_mode": fail_mode,
            }),
            Some((id, digest)) => json!({
                "bundle_id": id,
                "bundle_digest": digest,
                "decision": "not_evaluated",
                "reason": "engine_not_enabled",
                "mode": mode,
                "fail_mode": fail_mode,
            }),
        }
    }
}

/// `sha256:` and the digest of the canonical form of a value. This is how a parameter
/// object becomes a `params_hash` without any part of it leaving the process.
pub fn hash_of(value: &Value) -> String {
    let canonical = receipt_core::jcs::canonicalize(value);
    receipt_core::digest::prefixed(&receipt_core::digest::sha256(&canonical))
}
