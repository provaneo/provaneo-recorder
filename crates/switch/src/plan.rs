//! A signed revocation plan, as the executor sees it.
//!
//! The executor's first act is to refuse. A plan is only acted on when its signature
//! checks out against the trust root the operator configured, it names this tenant, and
//! it has not expired. Everything that reaches the executor's queue otherwise is noise:
//! that is the whole reason a plan is signed rather than merely sent.

use receipt_core::{digest, jcs, keys};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA: &str = "revocation-plan/v1";

/// Stage names, fixed. A sixth stage is a change to the contract, not a configuration.
pub const STAGE_NAMES: [&str; 5] = [
    "freeze_issuance",
    "invalidate_sessions",
    "withdraw_standing_permissions",
    "withdraw_application_access",
    "verify",
];

pub fn stage_name(stage: u8) -> &'static str {
    STAGE_NAMES
        .get(stage.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("unknown")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub schema: String,
    pub plan_id: String,
    pub tenant_id: String,
    pub mode: Mode,
    pub target: Target,
    pub reason: String,
    pub operator: Operator,
    pub compiled_at: String,
    pub not_after: String,
    pub stage_order: Vec<u8>,
    pub stage_order_source: String,
    pub stages: Vec<Stage>,
    /// Estates a connector is configured for and that the plan deliberately left out,
    /// with the reason. Present so that a reader sees what was not attempted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded: Vec<Excluded>,
    /// Detached, like a receipt's: outside the bytes it covers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
    /// The document exactly as it arrived.
    ///
    /// A detached signature covers the bytes somebody else wrote, so those are the bytes to
    /// check it against. Rebuilding the document out of this struct looked identical and was
    /// not: anything the control plane sends that this struct does not model is dropped on
    /// the way in, and an empty list we skip on the way out was there when the signature was
    /// made. The first hosted run on 29 December refused a plan the control plane had signed
    /// correctly, for exactly that reason. Verifying what arrived also means a plan carrying
    /// a member added after this code was written is still checkable here, which is the
    /// behaviour a format with a version number has to have.
    #[serde(skip)]
    received: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Revoke,
    Restore,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Revoke => "revoke",
            Mode::Restore => "restore",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Target {
    pub agent_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operator {
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Stage {
    pub stage: u8,
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub step_id: String,
    pub stage: u8,
    pub estate: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estate_instance: Option<String>,
    pub connector: String,
    pub action: String,
    #[serde(default)]
    pub params: Map<String, Value>,
    pub idempotency_key: String,
    #[serde(default)]
    pub compensation: Option<Compensation>,
    /// Whether the target was seen acting in this estate. `Some(true)` was seen,
    /// `Some(false)` was looked for and not seen, `None` means the control plane could not
    /// read its ledger and nobody looked. The three are different and the CLI says so:
    /// an empty answer used to arrive as `false`, which asserts something about evidence
    /// rather than reporting the lack of it.
    #[serde(default)]
    pub observed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Compensation {
    pub action: String,
    #[serde(default)]
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Excluded {
    pub estate: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signature {
    pub alg: String,
    pub key_id: String,
    pub value: String,
    pub canonicalization: String,
}

impl Plan {
    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut plan: Plan = serde_json::from_str(text).map_err(|e| format!("not a plan: {e}"))?;
        plan.received = serde_json::from_str(text).ok();
        if plan.schema != SCHEMA {
            return Err(format!("schema is {}, not {SCHEMA}", plan.schema));
        }
        if plan.reason.trim().is_empty() {
            return Err("a plan carries a reason, and this one is empty".into());
        }
        Ok(plan)
    }

    /// The plan without the member written after the bytes it covers.
    ///
    /// The document as it arrived wherever there is one, and this struct's own rendering
    /// only for a plan built in memory, which is tests and nothing else.
    pub fn body(&self) -> Value {
        let mut value = match &self.received {
            Some(received) => received.clone(),
            None => serde_json::to_value(self).unwrap_or(Value::Null),
        };
        if let Some(map) = value.as_object_mut() {
            map.remove("signature");
        }
        value
    }

    pub fn canonical(&self) -> Vec<u8> {
        jcs::canonicalize(&self.body())
    }

    /// `sha256:...` over the signed bytes. This is what goes in the receipt, so that a
    /// receipt names exactly which plan ran.
    pub fn digest(&self) -> String {
        digest::prefixed(&digest::sha256(&self.canonical()))
    }

    pub fn steps(&self) -> impl Iterator<Item = &Step> {
        self.stages.iter().flat_map(|stage| stage.steps.iter())
    }

    pub fn step(&self, step_id: &str) -> Option<&Step> {
        self.steps().find(|s| s.step_id == step_id)
    }

    /// Stages in the order this plan runs them, which is the tenant's order and not the
    /// order they happen to appear in the document.
    pub fn ordered_stages(&self) -> Vec<&Stage> {
        self.stage_order
            .iter()
            .filter_map(|n| self.stages.iter().find(|s| s.stage == *n))
            .collect()
    }

    /// Every refusal the executor owes, in one place.
    ///
    /// `now` is RFC 3339 in UTC. `tenant_id` is the tenant this executor was started for:
    /// an executor runs one tenant's plans and no other's.
    pub fn accept(
        &self,
        root: &keys::TrustRoot,
        tenant_id: &str,
        now: &str,
    ) -> Result<(), Refusal> {
        if self.tenant_id != tenant_id {
            return Err(Refusal::WrongTenant {
                plan: self.tenant_id.clone(),
                executor: tenant_id.to_string(),
            });
        }
        let Some(signature) = &self.signature else {
            return Err(Refusal::Unsigned);
        };
        if signature.alg != keys::ALG || signature.canonicalization != keys::CANONICALIZATION {
            return Err(Refusal::Unsupported(format!(
                "{} over {}",
                signature.alg, signature.canonicalization
            )));
        }
        let Some(epoch) = root.key(&signature.key_id) else {
            return Err(Refusal::UnknownKey(signature.key_id.clone()));
        };
        if let Some(bound) = &epoch.tenant_id {
            if bound != tenant_id {
                return Err(Refusal::WrongTenant {
                    plan: bound.clone(),
                    executor: tenant_id.to_string(),
                });
            }
        }
        match keys::within(&self.compiled_at, &epoch.not_before, &epoch.not_after) {
            Ok(true) => {}
            Ok(false) => return Err(Refusal::KeyOutsideWindow(signature.key_id.clone())),
            Err(e) => return Err(Refusal::Unsupported(e)),
        }
        keys::verify(&self.canonical(), &signature.value, &epoch.public_key)
            .map_err(Refusal::BadSignature)?;
        if !now.ends_with('Z') || !self.not_after.ends_with('Z') {
            return Err(Refusal::Unsupported("a plan's times are UTC".into()));
        }
        if now >= self.not_after.as_str() {
            return Err(Refusal::Expired {
                not_after: self.not_after.clone(),
                now: now.to_string(),
            });
        }
        if self.stage_order.is_empty() || self.stages.is_empty() {
            return Err(Refusal::Empty);
        }
        for stage in &self.stages {
            if stage.name != stage_name(stage.stage) {
                return Err(Refusal::Unsupported(format!(
                    "stage {} is named {}, not {}",
                    stage.stage,
                    stage.name,
                    stage_name(stage.stage)
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum Refusal {
    Unsigned,
    BadSignature(String),
    UnknownKey(String),
    KeyOutsideWindow(String),
    WrongTenant { plan: String, executor: String },
    Expired { not_after: String, now: String },
    Unsupported(String),
    Empty,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Unsigned => write!(f, "the plan is not signed, so nothing was run"),
            Refusal::BadSignature(why) => write!(f, "the plan's signature is not good: {why}"),
            Refusal::UnknownKey(key) => write!(
                f,
                "the plan is signed with {key}, which is not in this executor's trust root"
            ),
            Refusal::KeyOutsideWindow(key) => {
                write!(f, "{key} was not valid when the plan was compiled")
            }
            Refusal::WrongTenant { plan, executor } => write!(
                f,
                "the plan is for {plan} and this executor runs {executor}"
            ),
            Refusal::Expired { not_after, now } => write!(
                f,
                "the plan was good until {not_after} and it is now {now}. Compile it again"
            ),
            Refusal::Unsupported(what) => write!(f, "this executor cannot read the plan: {what}"),
            Refusal::Empty => write!(f, "the plan has no stages, so there is nothing to run"),
        }
    }
}
