//! Running a plan: stages in order, estates at the same time, one estate at a time with
//! itself.
//!
//! The ordering rules are the product, so they are stated here rather than implied.
//!
//! Stages run strictly in order, and a stage begins only when every step of the one
//! before has reached a terminal state, failure included. Within a stage, steps for
//! different estates run at the same time, because the whole point of the switch is that
//! six systems are asked at once. Steps for the same estate within a stage run one after
//! another in the order the plan lists them, because an estate that needs two calls
//! usually needs them in that order: a deny before a detach, never the other way round.
//!
//! A step is attempted again only when the estate said to wait. Anything else is reported
//! and the plan moves on, because a revocation that retries a permission refusal for a
//! minute is a revocation that has not happened for a minute.

use crate::connector::{Connector, EstateClient};
use crate::plan::{Plan, Step};
use crate::result::{
    CompensationResult, CompensationState, Executor, ProbeResult, Reporter, StepResult, SCHEMA,
};
use crate::step::{Detail, Outcome as StepOutcome, ProbeState, Reason, StepRequest, StepState};
use std::collections::BTreeMap;
use std::time::Instant;

pub trait Clock: Send + Sync {
    /// RFC 3339 in UTC, to the millisecond, the same shape as a receipt's `issued_at`.
    fn now(&self) -> String;
    fn sleep_ms(&self, ms: u64);
}

/// Where the credentials are. One client per estate, supplied by whoever starts the
/// executor. An estate with no client is a step that is reported, never one that is
/// quietly skipped.
pub type Clients<'a> = BTreeMap<String, &'a (dyn EstateClient + 'a)>;

/// How many times one step's result is sent before the operator is told it is unreported.
const REPORT_ATTEMPTS: u32 = 3;
/// The wait before the second attempt; it doubles for each one after that.
const REPORT_WAIT_MS: u64 = 500;

pub struct Runner<'a> {
    pub clock: &'a dyn Clock,
    pub reporter: &'a dyn Reporter,
    pub clients: Clients<'a>,
    pub executor: Executor,
    /// How many times a step is attempted when the estate asks us to wait. One means no
    /// retry at all.
    pub max_attempts: u32,
    /// The longest this executor waits when an estate asks for longer.
    pub max_wait_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanState {
    Planned,
    Executing,
    Completed,
    Partial,
    Compensated,
    Cancelled,
}

impl PlanState {
    pub fn as_str(self) -> &'static str {
        match self {
            PlanState::Planned => "planned",
            PlanState::Executing => "executing",
            PlanState::Completed => "completed",
            PlanState::Partial => "partial",
            PlanState::Compensated => "compensated",
            PlanState::Cancelled => "cancelled",
        }
    }
}

pub struct Outcome {
    pub results: Vec<StepResult>,
    pub state: PlanState,
}

impl<'a> Runner<'a> {
    pub fn new(
        clock: &'a dyn Clock,
        reporter: &'a dyn Reporter,
        clients: Clients<'a>,
        executor: Executor,
    ) -> Self {
        Self {
            clock,
            reporter,
            clients,
            executor,
            max_attempts: 3,
            max_wait_ms: 30_000,
        }
    }

    /// Runs the plan. `find` hands back the connector a step names, so that the set of
    /// connectors a build carries is decided in one place.
    pub fn run(
        &self,
        plan: &Plan,
        find: &(dyn Fn(&str) -> Option<Box<dyn Connector>> + Sync),
    ) -> Outcome {
        self.run_steps(plan, find, None)
    }

    /// Runs the plan, or only the steps named.
    ///
    /// A waiting runner is handed the steps that are still waiting, because a plan whose
    /// first stages were already carried out and reported must not have them done again:
    /// a step result is idempotent on its own key, so a repeat writes no second row, and
    /// the ACTION against the estate is not idempotent in the same way. `None` means the
    /// whole plan, which is what a person typing `switch run` asked for.
    pub fn run_steps(
        &self,
        plan: &Plan,
        find: &(dyn Fn(&str) -> Option<Box<dyn Connector>> + Sync),
        only: Option<&std::collections::BTreeSet<String>>,
    ) -> Outcome {
        let mut results: Vec<StepResult> = Vec::new();
        for stage in plan.ordered_stages() {
            let mut by_estate: BTreeMap<&str, Vec<&Step>> = BTreeMap::new();
            for step in &stage.steps {
                if only.is_some_and(|named| !named.contains(&step.step_id)) {
                    continue;
                }
                by_estate
                    .entry(step.estate.as_str())
                    .or_default()
                    .push(step);
            }
            let batches: Vec<Vec<&Step>> = by_estate.into_values().collect();
            let mut produced: Vec<Vec<StepResult>> = std::thread::scope(|scope| {
                let handles: Vec<_> = batches
                    .iter()
                    .map(|steps| scope.spawn(move || self.run_estate(plan, steps, find)))
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| {
                        handle.join().unwrap_or_else(|_| {
                            // A panicking connector is a bug in the connector, not a
                            // reason to lose the rest of the plan.
                            Vec::new()
                        })
                    })
                    .collect()
            });
            for batch in produced.drain(..) {
                results.extend(batch);
            }
        }
        let state = plan_state(&results);
        Outcome { results, state }
    }

    fn run_estate(
        &self,
        plan: &Plan,
        steps: &[&Step],
        find: &(dyn Fn(&str) -> Option<Box<dyn Connector>> + Sync),
    ) -> Vec<StepResult> {
        steps
            .iter()
            .map(|step| self.run_step(plan, step, find))
            .collect()
    }

    /// Runs one step and reports it before moving on.
    ///
    /// Reported as it finishes rather than at the end of the plan, because a queue holds a
    /// message for a day and a plan has to be recoverable from the record instead. An
    /// executor that dies half way through leaves every step it finished already written
    /// down, which is what lets somebody pick the plan up rather than start again.
    fn run_step(
        &self,
        plan: &Plan,
        step: &Step,
        find: &(dyn Fn(&str) -> Option<Box<dyn Connector>> + Sync),
    ) -> StepResult {
        let result = self.perform(plan, step, find);
        if let Err(e) = self.report(&result) {
            // Saying nothing here would leave the operator with a plan that looks stuck
            // while this machine has already acted on the estate.
            eprintln!("{}", unreported(step, result.state, &e));
        }
        result
    }

    /// Reports a step result, trying again when the report itself fails.
    ///
    /// A step result is idempotent on the step's own key, so re-sending the identical
    /// report either records it for the first time or answers the same way again: it
    /// cannot write a second row. The first hosted run lost a report to one timeout and
    /// left the plan waiting for a row that was never going to arrive, which is a worse
    /// outcome than a second request. The estate is not touched again either way: this
    /// re-sends what already happened and never re-runs it.
    fn report(&self, result: &StepResult) -> Result<(), String> {
        let mut last = Ok(());
        for attempt in 0..REPORT_ATTEMPTS {
            last = self.reporter.report(result);
            if last.is_ok() {
                return Ok(());
            }
            if attempt + 1 < REPORT_ATTEMPTS {
                self.clock.sleep_ms(REPORT_WAIT_MS << attempt);
            }
        }
        last
    }

    fn perform(
        &self,
        plan: &Plan,
        step: &Step,
        find: &(dyn Fn(&str) -> Option<Box<dyn Connector>> + Sync),
    ) -> StepResult {
        let started_at = self.clock.now();
        let timer = Instant::now();
        let request = request_for(plan, step);

        let Some(connector) = find(&step.connector) else {
            return self.finish(
                plan,
                step,
                1,
                StepOutcome::failed(
                    Reason::InvalidRequest,
                    Detail::message(format!(
                        "this executor does not carry {}. Upgrade it, or remove the estate from the plan",
                        step.connector
                    )),
                ),
                None,
                started_at,
                timer,
            );
        };
        let Some(client) = self.clients.get(step.estate.as_str()).copied() else {
            return self.finish(
                plan,
                step,
                1,
                StepOutcome::failed(
                    Reason::NoCredential,
                    Detail::message(format!(
                        "no credential is configured for {}, so it was not asked",
                        step.estate
                    )),
                ),
                None,
                started_at,
                timer,
            );
        };

        // Stage five reads an estate back. Nothing is withdrawn there, so a probe is the
        // whole of the step and its result carries what was observed.
        if step.stage == 5 {
            let probe = connector.probe(client, &request);
            let at = self.clock.now();
            let state = match probe.state {
                ProbeState::ConfirmedAbsent | ProbeState::StillPresent => StepState::Succeeded,
                ProbeState::Unavailable => StepState::Failed,
                ProbeState::NotSupported => StepState::Skipped,
            };
            let reason = match probe.state {
                ProbeState::Unavailable => Some(Reason::EstateUnreachable),
                ProbeState::NotSupported => Some(Reason::InvalidRequest),
                _ => None,
            };
            let detail = probe.detail.clone();
            let mut result = self.finish(
                plan,
                step,
                1,
                StepOutcome {
                    state,
                    reason,
                    detail,
                },
                None,
                started_at,
                timer,
            );
            result.probe = Some(ProbeResult::from(probe, at));
            return result;
        }

        let mut attempt = 1;
        let mut outcome = connector.execute(client, &request);
        while attempt < self.max_attempts && outcome.reason == Some(Reason::RateLimited) {
            let wait = outcome
                .detail
                .retry_after_ms
                .unwrap_or(1_000)
                .min(self.max_wait_ms);
            self.clock.sleep_ms(wait);
            attempt += 1;
            outcome = connector.execute(client, &request);
        }

        let compensation = match (outcome.state, outcome.reason) {
            (StepState::Failed, Some(reason)) if !reason.may_have_applied() => {
                Some(self.not_needed(step))
            }
            (StepState::Failed, _) => {
                Some(self.compensate(connector.as_ref(), client, step, &request))
            }
            _ => None,
        };
        self.finish(
            plan,
            step,
            attempt,
            outcome,
            compensation,
            started_at,
            timer,
        )
    }

    fn compensate(
        &self,
        connector: &dyn Connector,
        client: &dyn EstateClient,
        step: &Step,
        request: &StepRequest,
    ) -> CompensationResult {
        let action = step
            .compensation
            .as_ref()
            .map(|c| c.action.clone())
            .unwrap_or_else(|| "none".to_string());
        let started_at = self.clock.now();
        let Some(outcome) = connector.compensate(client, request) else {
            return CompensationResult {
                action,
                state: CompensationState::NotDeclared,
                reason: None,
                started_at: started_at.clone(),
                finished_at: started_at,
                detail: Detail::message(
                    "this action declares nothing that puts it back, so nothing was undone",
                ),
            };
        };
        CompensationResult {
            action,
            state: if outcome.state == StepState::Succeeded {
                CompensationState::Succeeded
            } else {
                CompensationState::Failed
            },
            reason: outcome.reason,
            started_at,
            finished_at: self.clock.now(),
            detail: outcome.detail,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        plan: &Plan,
        step: &Step,
        attempt: u32,
        outcome: StepOutcome,
        compensation: Option<CompensationResult>,
        started_at: String,
        timer: Instant,
    ) -> StepResult {
        StepResult {
            schema: SCHEMA.to_string(),
            plan_id: plan.plan_id.clone(),
            step_id: step.step_id.clone(),
            idempotency_key: step.idempotency_key.clone(),
            attempt,
            state: outcome.state,
            reason: outcome.reason,
            started_at,
            finished_at: self.clock.now(),
            duration_ms: timer.elapsed().as_millis() as u64,
            detail: outcome.detail,
            compensation,
            probe: None,
            executor: self.executor.clone(),
        }
    }

    fn not_needed(&self, step: &Step) -> CompensationResult {
        let at = self.clock.now();
        CompensationResult {
            action: step
                .compensation
                .as_ref()
                .map(|c| c.action.clone())
                .unwrap_or_else(|| "none".to_string()),
            state: CompensationState::NotNeeded,
            reason: None,
            started_at: at.clone(),
            finished_at: at,
            detail: Detail::message(
                "the estate refused the call before it could change anything, so there was nothing to undo",
            ),
        }
    }
}

pub fn request_for(plan: &Plan, step: &Step) -> StepRequest {
    StepRequest {
        plan_id: plan.plan_id.clone(),
        step_id: step.step_id.clone(),
        stage: step.stage,
        estate: step.estate.clone(),
        estate_instance: step.estate_instance.clone(),
        connector: step.connector.clone(),
        action: step.action.clone(),
        params: step.params.clone(),
        idempotency_key: step.idempotency_key.clone(),
    }
}

/// The plan state these results add up to.
///
/// Partial is sticky, and that is the point of it. A plan with a failed step whose
/// compensation did not succeed ends as partial and stays partial, because somebody has
/// to go and look. Nothing rounds it up to done.
pub fn plan_state(results: &[StepResult]) -> PlanState {
    if results.is_empty() {
        return PlanState::Planned;
    }
    if results.iter().any(|r| !r.state.is_terminal()) {
        return PlanState::Executing;
    }
    let failed: Vec<&StepResult> = results
        .iter()
        .filter(|r| r.state == StepState::Failed)
        .collect();
    // NotNeeded is not a repair. The call did not apply, so the target still has access
    // in that estate, and that is exactly what partial is for.
    let uncompensated = failed.iter().any(|r| {
        !matches!(
            r.compensation.as_ref().map(|c| c.state),
            Some(CompensationState::Succeeded)
        )
    });
    if uncompensated {
        return PlanState::Partial;
    }
    if !failed.is_empty() {
        return PlanState::Compensated;
    }
    if results.iter().any(|r| r.state == StepState::Cancelled) {
        return PlanState::Cancelled;
    }
    PlanState::Completed
}

/// What the operator is told when a step's result could not be reported.
///
/// The sentence names the step's OWN outcome. Saying a step was carried out when it
/// failed sends the reader to look for a change that was never made, and saying nothing
/// at all leaves the control plane's record quietly behind this machine.
fn unreported(step: &Step, state: StepState, error: &str) -> String {
    let outcome = match state {
        StepState::Succeeded => "was carried out",
        StepState::Failed => "failed here",
        StepState::Skipped => "was skipped",
        StepState::Cancelled => "was stopped",
        StepState::Pending | StepState::Running => "did not finish",
    };
    format!(
        "provaneo-recorder: {} {} {outcome} and the control plane was not told: {error}. \
         The record of this plan is behind what this machine did, so read the plan before \
         running anything against this estate again.",
        step.estate, step.action
    )
}

#[cfg(test)]
mod report_tests {
    use super::*;
    use std::sync::Mutex;

    /// Each test owns its own clock: a shared one records the waits of whichever test is
    /// running beside it, which is how a first version of this passed by luck.
    #[derive(Default)]
    struct Fixed {
        waits: Mutex<Vec<u64>>,
    }
    impl Clock for Fixed {
        fn now(&self) -> String {
            "2026-12-29T17:00:00.000Z".into()
        }
        fn sleep_ms(&self, ms: u64) {
            self.waits.lock().expect("not poisoned").push(ms);
        }
    }

    struct Flaky {
        failures: Mutex<u32>,
        calls: Mutex<u32>,
    }
    impl Reporter for Flaky {
        fn report(&self, _result: &StepResult) -> Result<(), String> {
            *self.calls.lock().expect("not poisoned") += 1;
            let mut left = self.failures.lock().expect("not poisoned");
            if *left == 0 {
                return Ok(());
            }
            *left -= 1;
            Err("timeout: global".into())
        }
    }

    fn result() -> StepResult {
        StepResult {
            schema: "revocation-step-result/v1".into(),
            plan_id: "rvp_1".into(),
            step_id: "rvs_1".into(),
            idempotency_key: "k1".into(),
            attempt: 1,
            state: StepState::Succeeded,
            reason: None,
            started_at: "2026-12-29T17:00:00.000Z".into(),
            finished_at: "2026-12-29T17:00:00.100Z".into(),
            duration_ms: 100,
            detail: Detail::default(),
            compensation: None,
            probe: None,
            executor: Executor {
                id: "ex_1".into(),
                version: "0.1.11".into(),
            },
        }
    }

    fn runner<'a>(clock: &'a Fixed, reporter: &'a Flaky) -> Runner<'a> {
        Runner::new(
            clock,
            reporter,
            Clients::new(),
            Executor {
                id: "ex_1".into(),
                version: "0.1.11".into(),
            },
        )
    }

    #[test]
    fn a_report_lost_to_one_timeout_is_sent_again_rather_than_abandoned() {
        let clock = Fixed::default();
        let reporter = Flaky {
            failures: Mutex::new(1),
            calls: Mutex::new(0),
        };
        assert!(runner(&clock, &reporter).report(&result()).is_ok());
        assert_eq!(*reporter.calls.lock().expect("not poisoned"), 2);
        assert_eq!(*clock.waits.lock().expect("not poisoned"), vec![500]);
    }

    #[test]
    fn a_report_that_never_lands_is_tried_a_fixed_number_of_times_and_then_reported_as_lost() {
        let clock = Fixed::default();
        let reporter = Flaky {
            failures: Mutex::new(u32::MAX),
            calls: Mutex::new(0),
        };
        let said = runner(&clock, &reporter)
            .report(&result())
            .expect_err("the report cannot land");
        assert_eq!(said, "timeout: global");
        assert_eq!(
            *reporter.calls.lock().expect("not poisoned"),
            REPORT_ATTEMPTS
        );
        assert_eq!(*clock.waits.lock().expect("not poisoned"), vec![500, 1_000]);
    }
}

#[cfg(test)]
mod unreported_tests {
    use super::*;

    fn step() -> Step {
        serde_json::from_value(serde_json::json!({
            "step_id": "rvs_1",
            "stage": 1,
            "estate": "mcp-gateway",
            "connector": "mcp-gateway",
            "action": "disable_registration",
            "idempotency_key": "k1"
        }))
        .expect("a step")
    }

    #[test]
    fn a_step_that_failed_is_not_described_as_carried_out() {
        let said = unreported(&step(), StepState::Failed, "timeout: global");
        assert!(said.contains("failed here"), "{said}");
        assert!(!said.contains("was carried out"), "{said}");
    }

    #[test]
    fn a_step_that_succeeded_says_so_and_says_the_record_is_behind() {
        let said = unreported(&step(), StepState::Succeeded, "timeout: global");
        assert!(said.contains("was carried out"), "{said}");
        assert!(said.contains("behind what this machine did"), "{said}");
    }
}

#[cfg(test)]
mod only_the_waiting_steps {
    use super::*;
    use crate::connector::{Declaration, EstateRequest, EstateResponse, Unreachable};
    use crate::step::{ProbeOutcome, ProbeState};
    use std::collections::BTreeSet;

    /// Succeeds at everything and reaches nothing.
    struct Counting;

    impl Connector for Counting {
        fn declaration(&self) -> Declaration {
            serde_json::from_value(serde_json::json!({
                "schema": "connector-capability/v1",
                "connector": "counting/1",
                "estate": "counting",
                "display_name": "A counting stand-in",
                "status": "available",
                "actions": [
                    { "action": "first", "stage": 1, "params": [], "compensation": null,
                      "probe": null, "reach": "Does nothing, and reaches nothing." },
                    { "action": "second", "stage": 4, "params": [], "compensation": null,
                      "probe": null, "reach": "Does nothing, and reaches nothing." }
                ]
            }))
            .expect("a declaration")
        }

        fn execute(&self, _client: &dyn EstateClient, _request: &StepRequest) -> StepOutcome {
            StepOutcome::succeeded(Detail::default())
        }

        fn compensate(
            &self,
            _client: &dyn EstateClient,
            _request: &StepRequest,
        ) -> Option<StepOutcome> {
            None
        }

        fn probe(&self, _client: &dyn EstateClient, _request: &StepRequest) -> ProbeOutcome {
            ProbeOutcome::new(ProbeState::NotSupported)
        }
    }

    struct Silent;
    impl Reporter for Silent {
        fn report(&self, _result: &StepResult) -> Result<(), String> {
            Ok(())
        }
    }

    struct Still;
    impl Clock for Still {
        fn now(&self) -> String {
            "2026-12-31T12:00:00.000Z".into()
        }
        fn sleep_ms(&self, _ms: u64) {}
    }

    struct Nothing;
    impl EstateClient for Nothing {
        fn call(&self, _request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
            Ok(EstateResponse {
                status: 200,
                body: serde_json::json!({}),
                retry_after_ms: None,
            })
        }
    }

    fn plan() -> Plan {
        Plan::from_json(
            &serde_json::json!({
                "schema": "revocation-plan/v1",
                "plan_id": "rvp_1",
                "tenant_id": "ten_test",
                "mode": "revoke",
                "target": { "agent_id": "agent:one" },
                "reason": "a test",
                "operator": { "subject": "s", "idp": "https://example.test" },
                "compiled_at": "2026-12-31T12:00:00.000Z",
                "not_after": "2126-12-31T12:15:00.000Z",
                "stage_order": [1, 2, 3, 4, 5],
                "stage_order_source": "default",
                "stages": [
                    { "stage": 1, "name": "freeze_issuance", "steps": [
                        { "step_id": "rvs_1", "stage": 1, "estate": "counting",
                          "connector": "counting/1", "action": "first", "params": {},
                          "idempotency_key": "k1", "observed": null, "reach": "nothing" }]},
                    { "stage": 4, "name": "withdraw_application_access", "steps": [
                        { "step_id": "rvs_4", "stage": 4, "estate": "counting",
                          "connector": "counting/1", "action": "second", "params": {},
                          "idempotency_key": "k4", "observed": null, "reach": "nothing" }]}
                ]
            })
            .to_string(),
        )
        .expect("a plan")
    }

    fn carried(only: Option<&BTreeSet<String>>) -> Vec<String> {
        let client = Nothing;
        let mut clients = Clients::new();
        clients.insert("counting".to_string(), &client as &dyn EstateClient);
        let clock = Still;
        let reporter = Silent;
        let runner = Runner::new(
            &clock,
            &reporter,
            clients,
            Executor {
                id: "ex_1".into(),
                version: "0.1.11".into(),
            },
        );
        runner
            .run_steps(
                &plan(),
                &|_| Some(Box::new(Counting) as Box<dyn Connector>),
                only,
            )
            .results
            .into_iter()
            .map(|result| result.step_id)
            .collect()
    }

    /// THE FAULT THIS PREVENTS: a waiting runner picking up a plan whose earlier stages
    /// were already carried out and reported would act on every estate a second time. A
    /// step result is idempotent on its own key, so the record would look right while the
    /// estate had been asked twice.
    #[test]
    fn a_runner_handed_one_step_carries_out_that_step_and_no_other() {
        let only: BTreeSet<String> = ["rvs_4".to_string()].into_iter().collect();
        assert_eq!(carried(Some(&only)), vec!["rvs_4".to_string()]);
    }

    /// A person typing `switch run` asked for the plan, not for part of it.
    #[test]
    fn a_runner_handed_nothing_in_particular_carries_out_the_whole_plan() {
        assert_eq!(
            carried(None),
            vec!["rvs_1".to_string(), "rvs_4".to_string()]
        );
    }
}
