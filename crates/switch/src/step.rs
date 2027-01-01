//! A step, and the only four answers a connector may give about one.
//!
//! The vocabulary is fixed in the contract and repeated here rather than paraphrased,
//! because a connector author reads this file and not the contract.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What the executor is asked to do. Carries identifiers the estate already holds and
/// never a credential: the credential lives in the client the connector was handed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepRequest {
    pub plan_id: String,
    pub step_id: String,
    pub stage: u8,
    pub estate: String,
    #[serde(default)]
    pub estate_instance: Option<String>,
    pub connector: String,
    pub action: String,
    #[serde(default)]
    pub params: Map<String, Value>,
    pub idempotency_key: String,
}

impl StepRequest {
    pub fn param(&self, name: &str) -> Result<&str, Outcome> {
        self.params
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                Outcome::failed(
                    Reason::InvalidRequest,
                    Detail::message(format!("the plan did not name {name}")),
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Pending,
    Running,
    Succeeded,
    Skipped,
    Failed,
    Cancelled,
}

impl StepState {
    pub fn is_terminal(self) -> bool {
        !matches!(self, StepState::Pending | StepState::Running)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            StepState::Pending => "pending",
            StepState::Running => "running",
            StepState::Succeeded => "succeeded",
            StepState::Skipped => "skipped",
            StepState::Failed => "failed",
            StepState::Cancelled => "cancelled",
        }
    }
}

/// Why a step is `failed` or `skipped`. One of these and nothing else, so that a
/// console, a receipt and a connector written next year all say the same word for the
/// same thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    RateLimited,
    NotPermitted,
    /// There was nothing in that estate to withdraw. Never a success: the plan records
    /// that nothing was there, and does not call it a revocation.
    TargetAbsent,
    EstateUnreachable,
    Conflict,
    InvalidRequest,
    ExpiredPlan,
    NoCredential,
    Internal,
}

impl Reason {
    /// Whether a failure for this reason might have changed the estate.
    ///
    /// A call the estate refused before it read it changed nothing, so there is nothing
    /// to undo and a compensating call would only add noise to the receipt. A call that
    /// timed out, or that the estate answered with its own error, may have applied, so it
    /// is compensated. The difference matters: a receipt that shows a compensation for a
    /// step that never ran reads as though something was half done.
    pub fn may_have_applied(self) -> bool {
        matches!(
            self,
            Reason::EstateUnreachable | Reason::Conflict | Reason::Internal
        )
    }
}

/// What the estate said. A status code, a short message it returned, and a retry hint.
/// Never a payload, never a credential, never a response body copied whole.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Detail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl Detail {
    pub fn code(code: impl ToString) -> Self {
        Self {
            code: Some(code.to_string()),
            ..Self::default()
        }
    }
    pub fn message(message: impl ToString) -> Self {
        Self {
            message: Some(message.to_string()),
            ..Self::default()
        }
    }
    pub fn with_message(mut self, message: impl ToString) -> Self {
        self.message = Some(message.to_string());
        self
    }
    pub fn with_retry_after_ms(mut self, ms: u64) -> Self {
        self.retry_after_ms = Some(ms);
        self
    }
}

/// One connector answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Outcome {
    pub state: StepState,
    #[serde(default)]
    pub reason: Option<Reason>,
    #[serde(default)]
    pub detail: Detail,
}

impl Outcome {
    pub fn succeeded(detail: Detail) -> Self {
        Self {
            state: StepState::Succeeded,
            reason: None,
            detail,
        }
    }
    pub fn failed(reason: Reason, detail: Detail) -> Self {
        Self {
            state: StepState::Failed,
            reason: Some(reason),
            detail,
        }
    }
    pub fn skipped(reason: Reason, detail: Detail) -> Self {
        Self {
            state: StepState::Skipped,
            reason: Some(reason),
            detail,
        }
    }
}

/// What a read-back found. Only `ConfirmedAbsent` means the estate was read and the
/// access is gone. `Unavailable` means we could not read it, and it never counts as
/// confirmation however many times it is retried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeState {
    ConfirmedAbsent,
    StillPresent,
    Unavailable,
    NotSupported,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeOutcome {
    pub state: ProbeState,
    /// What was read back, in the estate's own terms, small enough to put in a receipt.
    #[serde(default)]
    pub observed: Map<String, Value>,
    #[serde(default)]
    pub detail: Detail,
}

impl ProbeOutcome {
    pub fn new(state: ProbeState) -> Self {
        Self {
            state,
            observed: Map::new(),
            detail: Detail::default(),
        }
    }
    pub fn observing(state: ProbeState, key: &str, value: impl Into<Value>) -> Self {
        let mut observed = Map::new();
        observed.insert(key.to_string(), value.into());
        Self {
            state,
            observed,
            detail: Detail::default(),
        }
    }
    pub fn with_detail(mut self, detail: Detail) -> Self {
        self.detail = detail;
        self
    }
}
