//! `revocation-step-result/v1`: one attempt at one step, as the executor reports it.

use crate::step::{Detail, ProbeOutcome, ProbeState, Reason, StepState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA: &str = "revocation-step-result/v1";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub schema: String,
    pub plan_id: String,
    pub step_id: String,
    pub idempotency_key: String,
    pub attempt: u32,
    pub state: StepState,
    pub reason: Option<Reason>,
    pub started_at: String,
    pub finished_at: String,
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "is_empty_detail")]
    pub detail: Detail,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compensation: Option<CompensationResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe: Option<ProbeResult>,
    pub executor: Executor,
}

fn is_empty_detail(detail: &Detail) -> bool {
    detail.code.is_none() && detail.message.is_none() && detail.retry_after_ms.is_none()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompensationResult {
    pub action: String,
    pub state: CompensationState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    pub started_at: String,
    pub finished_at: String,
    #[serde(skip_serializing_if = "is_empty_detail")]
    pub detail: Detail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompensationState {
    Succeeded,
    Failed,
    /// The connector declared none for this action. Said out loud rather than left blank,
    /// because a blank reads as "nothing went wrong".
    NotDeclared,
    /// The estate refused the call before it could change anything, so there was nothing
    /// to undo.
    NotNeeded,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub state: ProbeState,
    pub at: String,
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub observed: Map<String, Value>,
    #[serde(skip_serializing_if = "is_empty_detail")]
    pub detail: Detail,
}

impl ProbeResult {
    pub fn from(outcome: ProbeOutcome, at: String) -> Self {
        Self {
            state: outcome.state,
            at,
            observed: outcome.observed,
            detail: outcome.detail,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Executor {
    pub id: String,
    pub version: String,
}

/// Where a step result goes. The real one posts to the control plane; the dry run and the
/// command line write where a person can read them.
pub trait Reporter: Send + Sync {
    fn report(&self, result: &StepResult) -> Result<(), String>;
}
