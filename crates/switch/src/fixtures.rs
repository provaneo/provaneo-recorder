//! The shared connector test set, and the client that replays it.
//!
//! FR-S-13: every connector passes the same six cases before it is allowed in a plan.
//! The cases are recorded request and response pairs on disk, so a connector is proved
//! against rate limiting, a permission refusal and a missing target without an account
//! anywhere and without waiting for an estate to misbehave on its own.
//!
//! A fixture holds no credential and no host. The connector under test never had either.

use crate::connector::{Connector, EstateClient, EstateRequest, EstateResponse, Unreachable};
use crate::step::{ProbeOutcome, ProbeState, Reason, StepRequest, StepState};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Mutex;

/// The six cases a connector must ship. A seventh of its own is welcome; one of these
/// missing is a test failure, not a gap in the documentation.
pub const REQUIRED_CASES: [&str; 6] = [
    "success",
    "partial_failure",
    "rate_limited",
    "permission_denied",
    "target_absent",
    "read_back",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fixture {
    pub schema: String,
    pub connector: String,
    /// One of `REQUIRED_CASES`, or a name of the connector's own.
    pub case: String,
    /// What the case is for, in one line, read out when it fails.
    pub note: String,
    pub request: FixtureRequest,
    #[serde(default)]
    pub exchanges: Vec<Exchange>,
    #[serde(default)]
    pub expect: Option<ExpectStep>,
    /// Present on `read_back`: the case calls `probe` rather than `execute`.
    #[serde(default)]
    pub expect_probe: Option<ExpectProbe>,
    /// Present on `partial_failure`: after the failure, the harness calls `compensate`
    /// and checks it, so a failure and its compensation are proved in one case.
    #[serde(default)]
    pub compensation: Option<Compensation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FixtureRequest {
    pub action: String,
    pub stage: u8,
    pub estate: String,
    #[serde(default)]
    pub estate_instance: Option<String>,
    #[serde(default)]
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Exchange {
    pub expect: EstateRequest,
    pub respond: EstateResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectStep {
    pub state: StepState,
    #[serde(default)]
    pub reason: Option<Reason>,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub retry_after_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectProbe {
    pub state: ProbeState,
    #[serde(default)]
    pub observed: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Compensation {
    #[serde(default)]
    pub exchanges: Vec<Exchange>,
    pub expect: ExpectStep,
}

impl Fixture {
    pub const SCHEMA: &'static str = "connector-fixture/v1";

    pub fn from_json(text: &str) -> Result<Self, String> {
        let fixture: Fixture =
            serde_json::from_str(text).map_err(|e| format!("not a fixture: {e}"))?;
        if fixture.schema != Self::SCHEMA {
            return Err(format!(
                "schema is {}, not {}",
                fixture.schema,
                Self::SCHEMA
            ));
        }
        Ok(fixture)
    }

    fn step_request(&self) -> StepRequest {
        StepRequest {
            plan_id: "rvp_01JQ8F3K2M4P6R8T0V2X4Z6B8D".into(),
            step_id: format!("rvs_fixture_{}", self.case),
            stage: self.request.stage,
            estate: self.request.estate.clone(),
            estate_instance: self.request.estate_instance.clone(),
            connector: self.connector.clone(),
            action: self.request.action.clone(),
            params: self.request.params.clone(),
            idempotency_key: format!("sha256:{}", "0".repeat(64)),
        }
    }
}

/// Replays recorded exchanges in order and insists the connector asked for exactly what
/// was recorded. A connector that quietly changes a call it makes fails here rather than
/// in somebody's incident.
pub struct FixtureClient {
    exchanges: Vec<Exchange>,
    seen: Mutex<Vec<EstateRequest>>,
    /// A call the fixture does not account for. Kept apart from the connector's own
    /// answer, because a connector reporting that an estate was unreachable and a fixture
    /// that does not match the calls the connector makes are different problems, and
    /// letting the second wear the clothes of the first is how a test set stops being
    /// worth running.
    fault: Mutex<Option<String>>,
}

impl FixtureClient {
    pub fn new(exchanges: Vec<Exchange>) -> Self {
        Self {
            exchanges,
            seen: Mutex::new(Vec::new()),
            fault: Mutex::new(None),
        }
    }

    pub fn fault(&self) -> Option<String> {
        self.fault.lock().unwrap().clone()
    }

    fn record_fault(&self, fault: String) -> Unreachable {
        let mut held = self.fault.lock().unwrap();
        if held.is_none() {
            *held = Some(fault.clone());
        }
        Unreachable::new(fault)
    }

    pub fn calls_made(&self) -> usize {
        self.seen.lock().unwrap().len()
    }

    /// Every recorded exchange was used, no call was made that was not recorded, and
    /// every call matched.
    pub fn drained(&self) -> Result<(), String> {
        if let Some(fault) = self.fault() {
            return Err(fault);
        }
        let made = self.calls_made();
        if made == self.exchanges.len() {
            return Ok(());
        }
        Err(format!(
            "{} recorded calls, {made} made: {}",
            self.exchanges.len(),
            if made < self.exchanges.len() {
                "the connector skipped one"
            } else {
                "the connector made one nobody recorded"
            }
        ))
    }
}

impl EstateClient for FixtureClient {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let mut seen = self.seen.lock().unwrap();
        let index = seen.len();
        seen.push(request.clone());
        let Some(exchange) = self.exchanges.get(index) else {
            return Err(self.record_fault(format!(
                "call {} was not recorded: {} {}",
                index + 1,
                request.method,
                request.path
            )));
        };
        if &exchange.expect != request {
            return Err(self.record_fault(format!(
                "call {} is not the recorded one.\n  recorded: {}\n  made:     {}",
                index + 1,
                serde_json::to_string(&exchange.expect).unwrap_or_default(),
                serde_json::to_string(request).unwrap_or_default()
            )));
        }
        Ok(exchange.respond.clone())
    }
}

/// Runs one fixture against one connector. The error is the whole report, because a
/// connector author reading a failure wants the case, the note and the difference.
pub fn run(connector: &dyn Connector, fixture: &Fixture) -> Result<(), String> {
    let declaration = connector.declaration();
    declaration
        .check()
        .map_err(|e| format!("declaration: {e}"))?;
    if declaration.connector != fixture.connector {
        return Err(format!(
            "fixture is for {}, connector is {}",
            fixture.connector, declaration.connector
        ));
    }
    let request = fixture.step_request();

    if let Some(expected) = &fixture.expect_probe {
        let action = declaration
            .action(&fixture.request.action)
            .ok_or_else(|| format!("{} is not a declared action", fixture.request.action))?;
        if action.probe.is_none() && expected.state != ProbeState::NotSupported {
            return Err(format!(
                "{} declares no probe, so it cannot answer {:?}",
                action.action, expected.state
            ));
        }
        let client = FixtureClient::new(fixture.exchanges.clone());
        let got = connector.probe(&client, &request);
        if let Some(fault) = client.fault() {
            return Err(fault);
        }
        check_probe(expected, &got)?;
        return client.drained();
    }

    let expected = fixture
        .expect
        .as_ref()
        .ok_or("a fixture declares expect or expect_probe")?;
    let client = FixtureClient::new(fixture.exchanges.clone());
    let got = connector.execute(&client, &request);
    if let Some(fault) = client.fault() {
        return Err(fault);
    }
    check_step(expected, &got.state, &got.reason, &got.detail)?;
    client.drained()?;

    if let Some(compensation) = &fixture.compensation {
        let client = FixtureClient::new(compensation.exchanges.clone());
        let Some(got) = connector.compensate(&client, &request) else {
            return Err(format!(
                "{} declares a compensation in the fixture and the connector has none",
                fixture.request.action
            ));
        };
        if let Some(fault) = client.fault() {
            return Err(format!("compensation: {fault}"));
        }
        check_step(&compensation.expect, &got.state, &got.reason, &got.detail)
            .map_err(|e| format!("compensation: {e}"))?;
        client.drained().map_err(|e| format!("compensation: {e}"))?;
    }
    Ok(())
}

fn check_step(
    expected: &ExpectStep,
    state: &StepState,
    reason: &Option<Reason>,
    detail: &crate::step::Detail,
) -> Result<(), String> {
    if *state != expected.state {
        return Err(format!("state is {state:?}, expected {:?}", expected.state));
    }
    if *reason != expected.reason {
        return Err(format!(
            "reason is {reason:?}, expected {:?}",
            expected.reason
        ));
    }
    if expected.code.is_some() && detail.code != expected.code {
        return Err(format!(
            "detail.code is {:?}, expected {:?}",
            detail.code, expected.code
        ));
    }
    if expected.retry_after_ms.is_some() && detail.retry_after_ms != expected.retry_after_ms {
        return Err(format!(
            "detail.retry_after_ms is {:?}, expected {:?}",
            detail.retry_after_ms, expected.retry_after_ms
        ));
    }
    Ok(())
}

fn check_probe(expected: &ExpectProbe, got: &ProbeOutcome) -> Result<(), String> {
    if got.state != expected.state {
        return Err(format!(
            "probe state is {:?}, expected {:?}",
            got.state, expected.state
        ));
    }
    for (key, value) in &expected.observed {
        match got.observed.get(key) {
            Some(seen) if seen == value => {}
            Some(seen) => return Err(format!("probe observed {key}={seen}, expected {value}")),
            None => return Err(format!("probe observed nothing for {key}")),
        }
    }
    Ok(())
}

/// Every fixture in a directory, and the check that the six required cases are there.
pub fn load_directory(path: &std::path::Path) -> Result<Vec<Fixture>, String> {
    let mut files: Vec<_> = std::fs::read_dir(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let mut fixtures = Vec::new();
    for file in files {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        fixtures.push(Fixture::from_json(&text).map_err(|e| format!("{}: {e}", file.display()))?);
    }
    Ok(fixtures)
}

pub fn missing_required_cases(fixtures: &[Fixture]) -> Vec<&'static str> {
    REQUIRED_CASES
        .into_iter()
        .filter(|required| !fixtures.iter().any(|f| f.case == *required))
        .collect()
}
