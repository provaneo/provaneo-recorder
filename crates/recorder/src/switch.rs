//! The off switch, at the command line.
//!
//! Five verbs, because an operator reaching for this is usually having a bad day:
//! `off` previews, `run` carries out a preview, `show` reports, `stop` stops the stages
//! that have not begun, and `on` previews putting the access back.
//!
//! Nothing here can run anything by itself. `off` compiles a preview and runs nothing,
//! and `run` needs the plan's identifier and the target typed out, so there is no single
//! command that both decides and acts. That is deliberate: every other guardrail can be
//! argued about, and this one cannot be walked past.

use recorder_core::config::{Config, Skeleton, SwitchSection};
use recorder_switch::connector::EstateClient;
use recorder_switch::connectors;
use recorder_switch::plan::{Mode, Plan};
use recorder_switch::result::Executor;
use recorder_switch::runner::{Clients, PlanState, Runner};
use recorder_switch::{ControlPlane, HttpEstate};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// What the operator typed, kept together so the dispatch stays legible.
pub struct Args {
    pub target: Option<String>,
    pub reason: Option<String>,
    pub plan: Option<String>,
    pub confirm: Option<String>,
}

/// What this build can reach, and what it cannot.
///
/// Printed rather than documented, because a connector's status and its honest sentence
/// are the two things an operator needs before an incident and the two things most likely
/// to be out of date in a document.
/// Prints the `[switch]` block a runner needs, serialised from the type that reads it.
///
/// It exists because two surfaces were about to carry a hand-written copy of that block.
/// A configuration written out by hand somewhere else is wrong the day a member is added,
/// and five of these nine were added or defaulted inside a week.
pub fn config_block(as_json: bool) -> Result<(), String> {
    let version = env!("CARGO_PKG_VERSION");
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&Skeleton::document(version)).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    println!("provaneo-recorder {version}");
    println!("{}", Skeleton::NOTE);
    println!();
    print!("{}", Skeleton::toml());
    Ok(())
}

pub fn systems(as_json: bool) -> Result<(), String> {
    let declarations: Vec<_> = connectors::all()
        .iter()
        .map(|connector| connector.declaration())
        .collect();
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&declarations).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    for declaration in &declarations {
        println!(
            "{}  {}",
            declaration.estate,
            match declaration.status {
                recorder_switch::Status::Available => "ready to use",
                recorder_switch::Status::ComingSoon =>
                    "coming soon: built and tested, not yet run against a live account, so it \
                     is in no plan",
            }
        );
        for action in &declaration.actions {
            println!("  stage {} {}", action.stage, action.action);
            println!("      {}", action.reach);
            match &action.compensation {
                Some(compensation) => println!("      if it fails: {compensation}"),
                None => println!("      if it fails: nothing puts this back"),
            }
            match &action.probe {
                Some(probe) => println!("      read back with: {probe}"),
                None => println!("      cannot be read back, so nothing will confirm it"),
            }
        }
        println!();
    }
    Ok(())
}

pub fn off(config: Config, args: Args) -> Result<(), String> {
    preview(config, args, Mode::Revoke)
}

pub fn on(config: Config, args: Args) -> Result<(), String> {
    preview(config, args, Mode::Restore)
}

/// Why an estate was left out, in the words the console and the hosted service use for
/// the same code. A reader of a preview is deciding whether to run it, and a code they
/// have to look up is a reader who guesses.
fn why(reason: &str) -> String {
    match reason {
        "connector_coming_soon" => {
            "coming soon, so it is in no plan. Remove the access there yourself".into()
        }
        "estate_not_connected" => {
            "this runner holds no credential for it, so nothing here can reach it".into()
        }
        "no_status_declared" => {
            "its capability document declares no status, so it is in no plan".into()
        }
        "no_compensation_accepted" => {
            "the only action it has cannot be undone, and nobody has accepted that in writing"
                .into()
        }
        "no_revoking_action" => "it declares nothing that withdraws access".into(),
        "no_restore_action" => "it declares nothing that puts access back".into(),
        "stage_not_in_order" => "its stage is not in the order this plan runs".into(),
        other => other.replace('_', " "),
    }
}

fn preview(config: Config, args: Args, mode: Mode) -> Result<(), String> {
    let switch = section(&config)?;
    let control = control_plane(switch);
    let target = args.target.ok_or("--target names the agent")?;
    let reason = args
        .reason
        .filter(|reason| !reason.trim().is_empty())
        .ok_or("--reason is required. It is kept in the receipt.")?;

    // The estates this runner holds credentials for, named in the configuration. The
    // control plane compiles for these and leaves the rest out by name, because a step
    // for an estate this runner cannot reach fails on the one day it is needed.
    let connected: Vec<&str> = switch.estates.keys().map(String::as_str).collect();
    let answer = control.request_plan(&json!({
        "target": { "agent_id": target },
        "reason": reason,
        "mode": mode.as_str(),
        "dry_run": true,
        "connected_estates": connected,
    }))?;
    let plan = Plan::from_json(&answer["plan"].to_string())?;
    print_plan(&plan, &answer);

    println!();
    println!("Nothing has been run. To carry this out:");
    println!();
    println!(
        "  provaneo-recorder switch run --config <your config> --plan {} --confirm '{}'",
        plan.plan_id,
        plan.target
            .display
            .as_deref()
            .unwrap_or(&plan.target.agent_id)
    );
    println!();
    println!(
        "This preview is good until {}. After that it is rebuilt and shown again before it \
         can run.",
        plan.not_after
    );
    Ok(())
}

pub fn show(config: Config, args: Args) -> Result<(), String> {
    let switch = section(&config)?;
    let control = control_plane(switch);
    let plan_id = args.plan.ok_or("--plan names the run")?;
    let answer = control.read(&plan_id)?;
    // The record says what happened; the signed plan says what was asked for, and it is a
    // document of its own at `/plan`. This used to read `answer["plan"]`, which the
    // development control plane nested and the hosted service does not, so against the
    // real service it failed with "invalid type: null, expected struct Plan".
    let plan = match answer.get("plan") {
        Some(value) if !value.is_null() => Plan::from_json(&value.to_string())?,
        _ => control.signed_plan(&plan_id)?,
    };
    println!(
        "{} is {}.",
        plan.plan_id,
        answer["state"].as_str().unwrap_or("unknown")
    );
    println!();
    print_plan(&plan, &answer);
    print_results(&answer);
    Ok(())
}

pub fn stop(config: Config, args: Args) -> Result<(), String> {
    let switch = section(&config)?;
    let control = control_plane(switch);
    let plan_id = args.plan.ok_or("--plan names the run")?;
    let answer = control.cancel(&plan_id)?;
    println!(
        "{}",
        answer["message"]["message"]
            .as_str()
            .unwrap_or("The run was stopped.")
    );
    println!();
    println!(
        "Nothing that already ran has been put back. To put access back, use `switch on`, \
         which is a run of its own with a receipt of its own."
    );
    Ok(())
}

/// Whether this command has to promote the plan before carrying it out.
///
/// A plan still waiting is promoted from here. A plan already executing was promoted by
/// somebody else, usually an operator in the console, and is carried out as it stands. A
/// runner that insisted on promoting it itself would need `revocations:write`, the scope
/// that starts a revocation, and the claim this design rests on is that a stolen runner
/// credential cannot start one. Anything else has settled, and a settled plan is never run
/// again.
fn promotion_needed(state: &str) -> Result<bool, String> {
    match state {
        "planned" => Ok(true),
        "executing" => Ok(false),
        settled => Err(format!(
            "this plan is {settled} and cannot be run again. A plan is carried out once; \
             putting access back is `switch on`, which is a run of its own."
        )),
    }
}

/// Carries out a preview. Everything that can refuse is asked before a single estate is
/// touched: the control plane checks the role, the age of the preview and the typed
/// target, and this executor checks the plan's signature.
pub fn run(config: Config, args: Args) -> Result<(), String> {
    let switch = section(&config)?;
    let control = control_plane(switch);
    let plan_id = args.plan.ok_or("--plan names the preview to carry out")?;
    let typed = args
        .confirm
        .ok_or("--confirm takes the target's name, typed out. Nothing runs without it.")?;

    let record = control.read(&plan_id)?;
    let promote = promotion_needed(record["state"].as_str().unwrap_or("planned"))?;
    if promote {
        control.execute(&plan_id, &typed)?;
    }
    let promoted_elsewhere = !promote;

    let plan = control.signed_plan(&plan_id)?;
    // The guardrail is checked wherever the promotion did not happen. When the control
    // plane promoted it, it checked the name typed there; when the console did, this is
    // the only place the name typed HERE is compared with the plan in hand.
    if promoted_elsewhere && typed != plan.target.agent_id {
        return Err(format!(
            "409: The name you typed does not match {}. Nothing has been run.",
            plan.target.agent_id
        ));
    }
    verify(&config, switch, &plan)?;
    match carry_out(switch, &control, &plan, None)? {
        PlanState::Partial => Err("this run is partial, and stays partial until the \
             missing steps are run again."
            .into()),
        _ => Ok(()),
    }
}

/// Reads the trust root this machine was given and refuses anything it does not cover.
///
/// The root never comes from the control plane: a key list served by the service that
/// signs the plans proves only that the answer agrees with itself.
fn verify(config: &Config, switch: &SwitchSection, plan: &Plan) -> Result<(), String> {
    let root = receipt_core::keys::TrustRoot::from_json(
        &std::fs::read_to_string(&switch.trust_root)
            .map_err(|e| format!("{}: {e}", switch.trust_root.display()))?,
    )?;
    plan.accept(&root, &config.tenant.id, &recorder_core::time::now())
        .map_err(|refusal| format!("this plan was not run: {refusal}"))
}

/// Carries out a plan this machine has already accepted, and prints what happened.
fn carry_out(
    switch: &SwitchSection,
    control: &ControlPlane,
    plan: &Plan,
    only: Option<&BTreeSet<String>>,
) -> Result<PlanState, String> {
    println!("{}", banner(plan));
    println!("Reason: {}", plan.reason);
    println!();

    // One client per estate, holding that estate's own credential, read from a file on
    // this machine. Nothing in this map has ever been near the control plane.
    let owned: Vec<(String, HttpEstate)> = switch
        .estates
        .iter()
        .map(|(estate, settings)| {
            (
                estate.clone(),
                HttpEstate::new(&settings.address, &settings.token_file, switch.timeout_ms),
            )
        })
        .collect();
    let mut clients: Clients = Clients::new();
    for (estate, client) in &owned {
        clients.insert(estate.clone(), client as &dyn EstateClient);
    }

    let clock = Clock;
    let runner = Runner {
        clock: &clock,
        reporter: control,
        clients,
        executor: Executor {
            id: switch.executor_id.clone(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
        max_attempts: switch.max_attempts,
        max_wait_ms: switch.max_wait_ms,
    };

    let outcome = runner.run_steps(plan, &|connector| connectors::find(connector), only);
    for result in &outcome.results {
        let step = plan.step(&result.step_id);
        println!(
            "  {} {} {}{}",
            mark(result.state.as_str()),
            step.map(|s| s.estate.as_str()).unwrap_or("?"),
            step.map(|s| s.action.as_str()).unwrap_or("?"),
            detail(result),
        );
    }
    println!();
    // The sentence a person reads at the end belongs to the control plane, which is the
    // only side that counts how many systems were read back. This prints what it said.
    //
    // A PASS OVER PART OF A PLAN MUST NOT SETTLE IT. A work list holds one stage at a
    // time, so a runner carrying out stage 4 has results that add up to "completed" while
    // the read-back has not happened yet, and the fallback sentence would say the run was
    // completed. Where only some steps were asked for, the sentence is printed only if the
    // control plane itself has one.
    match only {
        None => println!("{}", settlement(control, plan, &outcome.state)),
        Some(_) => {
            if let Some(sentence) = sentence_from(control, &plan.plan_id) {
                println!("{sentence}");
            }
        }
    }
    for step in plan.steps() {
        if let Some(reach) = &step.reach {
            if step.stage != 5 {
                println!();
                println!("  {}: {reach}", step.estate);
            }
        }
    }
    Ok(outcome.state)
}

/// The line a run opens with, which has to say which direction it is going.
///
/// It was hard-coded to the revoke wording, so the first hosted restore announced itself
/// as switching the agent off. Harmless to somebody who knows what they asked for, and
/// the exact opposite of the truth to anybody reading over their shoulder in an incident.
fn banner(plan: &Plan) -> String {
    let doing = match plan.mode {
        Mode::Revoke => format!("Switching {} off", plan.target.agent_id),
        Mode::Restore => format!("Putting access back for {}", plan.target.agent_id),
    };
    format!(
        "{doing}. {} steps, in {} stages.",
        plan.steps().count(),
        plan.stages.len()
    )
}

/// The settlement sentence a plan record carries, in either shape the engine answers with.
///
/// `message` is `{ code, message }` from the engine and a flattened string from some
/// callers. Neither is rewritten here: this command prints what the control plane said,
/// because the sentence has one owner and it is not this program.
fn sentence_in(record: &Value) -> Option<String> {
    match record.get("message")? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Object(map) => map
            .get("message")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn settlement(control: &ControlPlane, plan: &Plan, state: &PlanState) -> String {
    if let Some(said) = sentence_from(control, &plan.plan_id) {
        return said;
    }
    without_a_sentence(plan, state)
}

/// The control plane's own sentence for this plan, if it has one.
///
/// Either the answer to the settling step carried it, or the record holds it. Nothing is
/// invented here: an absence is an absence, because no sentence yet and no sentence are
/// different things and this program cannot tell them apart.
fn sentence_from(control: &ControlPlane, plan_id: &str) -> Option<String> {
    if let Some(said) = control.settlement() {
        return Some(said);
    }
    // The answer to the settling step can arrive before the service has written the
    // sentence, so the record is read once more before anything is said about it. The
    // first hosted switch-off printed that the control plane had sent no sentence while
    // the service held one: a reading taken at one instant, reported as what is.
    control.read(plan_id).ok().and_then(|r| sentence_in(&r))
}

/// What is printed where the control plane has still said nothing.
///
/// NOTHING IS SAID ABOUT THE ABSENCE: no sentence yet and no sentence are different
/// things, and this program cannot tell them apart. The state is named and the one limit
/// that holds whatever the counts were is said.
fn without_a_sentence(plan: &Plan, state: &PlanState) -> String {
    match state {
        PlanState::Completed if plan.mode == Mode::Restore => {
            "The run is completed. Access has been put back in the systems above.".to_string()
        }
        PlanState::Completed => {
            "The run is completed. A token this agent already holds elsewhere can keep \
             working until it expires."
                .to_string()
        }
        PlanState::Compensated => {
            "A step failed and what it had done was put back. The access it was meant to \
             withdraw is still there."
                .to_string()
        }
        PlanState::Partial => format!(
            "Some steps were not carried out, so {} may still have access in the systems \
             marked above. This run stays partial until somebody runs them again.",
            plan.target.agent_id
        ),
        PlanState::Cancelled => {
            "The run was stopped. What already ran has not been put back.".to_string()
        }
        other => format!("The run is {}.", other.as_str()),
    }
}

fn mark(state: &str) -> &'static str {
    match state {
        "succeeded" => "done   ",
        "skipped" => "nothing",
        "failed" => "FAILED ",
        "cancelled" => "stopped",
        _ => "running",
    }
}

fn detail(result: &recorder_switch::StepResult) -> String {
    let mut parts = Vec::new();
    if let Some(reason) = &result.reason {
        parts.push(format!("{reason:?}").to_lowercase());
    }
    if let Some(message) = &result.detail.message {
        parts.push(message.clone());
    }
    if let Some(probe) = &result.probe {
        parts.push(match probe.state {
            recorder_switch::ProbeState::ConfirmedAbsent => "read back: the access is gone".into(),
            recorder_switch::ProbeState::StillPresent => {
                "read back: the agent is still there".to_string()
            }
            recorder_switch::ProbeState::Unavailable => {
                "could not be read back, so nothing is confirmed".to_string()
            }
            recorder_switch::ProbeState::NotSupported => {
                "this system cannot be read back".to_string()
            }
        });
    }
    if let Some(compensation) = &result.compensation {
        parts.push(format!(
            "compensation {}",
            format!("{:?}", compensation.state).to_lowercase()
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("  ({})", parts.join("; "))
    }
}

fn print_plan(plan: &Plan, answer: &Value) {
    println!(
        "{} {}",
        if plan.mode == Mode::Restore {
            "Putting access back for"
        } else {
            "Switching off"
        },
        plan.target.agent_id
    );
    println!("Reason: {}", plan.reason);
    println!();
    for stage in plan.ordered_stages() {
        println!("Stage {}, {}:", stage.stage, stage.name.replace('_', " "));
        for step in &stage.steps {
            println!(
                "  {} {}{}",
                step.estate,
                step.action,
                match step.observed {
                    Some(true) => "",
                    Some(false) => "  (this agent has not been seen acting here)",
                    None => "  (whether this agent acted here could not be read)",
                }
            );
            if let Some(reach) = &step.reach {
                println!("      {reach}");
            }
            match &step.compensation {
                Some(compensation) => {
                    println!("      if it fails: {}", compensation.action)
                }
                None => println!("      if it fails: nothing puts this back"),
            }
        }
        println!();
    }
    if !plan.excluded.is_empty() {
        println!("Left out of this run:");
        for excluded in &plan.excluded {
            println!("  {}: {}", excluded.estate, why(&excluded.reason));
        }
        println!();
    }
    if let Some(warnings) = answer["warnings"].as_array() {
        for warning in warnings {
            if let Some(message) = warning["message"].as_str() {
                println!("Note: {message}");
            }
        }
    }
}

fn print_results(answer: &Value) {
    let Some(steps) = answer["steps"].as_array() else {
        return;
    };
    if steps.is_empty() {
        return;
    }
    println!("What happened:");
    for step in steps {
        println!(
            "  {} {} {}",
            mark(step["state"].as_str().unwrap_or("")),
            step["estate"].as_str().unwrap_or("?"),
            step["step_id"].as_str().unwrap_or("?")
        );
    }
}

fn section(config: &Config) -> Result<&SwitchSection, String> {
    config.switch.as_ref().ok_or_else(|| {
        "this configuration has no [switch] section, so this installation cannot carry out a \
         revocation. Add one naming the control plane, the trust root and one estate per \
         connected system."
            .to_string()
    })
}

fn control_plane(switch: &SwitchSection) -> ControlPlane {
    ControlPlane::new(&switch.control_plane, &switch.token_file, switch.timeout_ms)
}

struct Clock;

impl recorder_switch::Clock for Clock {
    fn now(&self) -> String {
        recorder_core::time::now()
    }
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Waits for work and carries it out, until somebody stops it.
///
/// This is the half of the off switch that was missing. The control plane compiles and
/// signs a plan and hands its steps over, and the credentials live here, so until now a
/// person had to be at this machine typing an identifier at the moment of an incident,
/// which is the moment nobody is at a machine.
///
/// WHAT IT STILL CANNOT DO IS DECIDE. It carries out plans somebody else promoted, and
/// the key it presents holds two scopes: read a plan, report a step. It cannot request,
/// compile, sign or promote one. So the sentence this product rests on survives a runner
/// that acts without a person present: the half that holds the credentials cannot author
/// the instruction.
pub fn follow(config: Config, args: Args) -> Result<(), String> {
    let switch = section(&config)?;
    let control = control_plane(switch);
    let once = args.confirm.as_deref() == Some("once");

    println!(
        "Waiting for work as {}, against {}.",
        switch.executor_id, switch.control_plane
    );
    println!("Nothing runs here unless somebody promotes it. Stop with Ctrl-C.");
    println!();

    let clock = Clock;
    let mut waiting =
        recorder_switch::Waiting::new(switch.follow_floor_ms, switch.follow_ceiling_ms);
    // A plan this machine cannot accept is named once rather than at every poll: an
    // operator reading the same refusal every five seconds learns to ignore the window.
    let mut spoken: BTreeSet<String> = BTreeSet::new();
    // Steps this process has already carried out.
    //
    // A STEP KEEPS APPEARING ON THE WORK LIST UNTIL A RESULT IS REPORTED FOR IT. So where
    // reporting is what is broken, and a result has been sent its three times and not
    // landed, the step is still waiting as far as the control plane is concerned. Without
    // this the runner would perform it against the estate again on every pass, for as long
    // as the reporting fault lasts: an estate asked the same thing every few seconds
    // because of a fault that has nothing to do with it.
    let mut done_here = recorder_switch::follow::CarriedHere::default();
    loop {
        let found = match control.work() {
            Ok(found) => found,
            Err(e) => {
                // A refusal about this key is not something waiting longer will fix.
                if e.starts_with("403") {
                    return Err(format!(
                        "{e}\nThis key cannot read what is waiting. An executor key holds \
                         revocations:read and revocations:report; check which key this \
                         machine is presenting."
                    ));
                }
                println!("{}", now_line(&format!("could not ask for work: {e}")));
                Vec::new()
            }
        };

        let mut carried = false;
        for item in &found {
            match recorder_switch::handling(&item.state) {
                recorder_switch::Handling::CarryOut => {}
                recorder_switch::Handling::NotPromoted => continue,
                recorder_switch::Handling::Settled => continue,
                recorder_switch::Handling::Unknown => {
                    if spoken.insert(item.plan_id.clone()) {
                        println!(
                            "{}",
                            now_line(&format!(
                                "{} is {}, which this build does not know, so it was left \
                                 alone",
                                item.plan_id, item.state
                            ))
                        );
                    }
                    continue;
                }
            }
            // Nothing waiting on a plan that has not settled: every step has been
            // reported and the control plane is still finishing. It stays listed because
            // disappearing would read as settled, and there is nothing here to do.
            if item.steps.as_ref().is_some_and(|steps| steps.is_empty()) {
                continue;
            }
            let plan = match control.signed_plan(&item.plan_id) {
                Ok(plan) => plan,
                Err(e) => {
                    println!(
                        "{}",
                        now_line(&format!("could not read {}: {e}", item.plan_id))
                    );
                    continue;
                }
            };
            if let Err(refusal) = verify(&config, switch, &plan) {
                if spoken.insert(item.plan_id.clone()) {
                    println!("{}", now_line(&format!("{}: {refusal}", item.plan_id)));
                }
                continue;
            }
            carried = true;
            println!("{}", now_line(&format!("carrying out {}", item.plan_id)));
            // Only the steps the control plane says are waiting. A plan whose earlier
            // stages were carried out and reported must not have them done again: the
            // result would write no second row, and the estate would be acted on twice.
            let waiting: Option<BTreeSet<String>> = match item.steps.as_ref() {
                None => None,
                Some(ids) => match done_here.waiting(ids) {
                    Some(fresh) => Some(fresh),
                    None => {
                        if spoken.insert(format!("{}:unreported", item.plan_id)) {
                            println!(
                                "{}",
                                now_line(&format!(
                                    "{} is still waiting on steps this machine has already \
                                     carried out, so their results never landed. Nothing \
                                     was done again.",
                                    item.plan_id
                                ))
                            );
                        }
                        continue;
                    }
                },
            };
            match carry_out(switch, &control, &plan, waiting.as_ref()) {
                // The state comes from the record rather than from this pass: a pass over
                // one stage of a plan is not the plan, and saying otherwise is the false
                // reassurance this product cannot afford. Where the record cannot be read,
                // nothing is claimed about the state at all.
                Ok(_) => {
                    let state = control
                        .read(&item.plan_id)
                        .ok()
                        .and_then(|record| record["state"].as_str().map(str::to_string));
                    match state {
                        Some(state) => {
                            println!("{}", now_line(&format!("{} is {state}", item.plan_id)))
                        }
                        None => println!(
                            "{}",
                            now_line(&format!("carried out what was waiting on {}", item.plan_id))
                        ),
                    }
                }
                // One plan failing is not a reason to stop waiting for the next: this
                // process is the only thing that will carry out the next one either.
                Err(e) => println!("{}", now_line(&format!("{}: {e}", item.plan_id))),
            }
            println!();
        }

        // A work list holds the steps of the LOWEST stage that still has anything to do,
        // because a stage does not begin until the one before it has finished. So a plan
        // is carried out over several passes, and a pass that did something asks again at
        // once: sleeping here would leave a switch-off half done for the length of the
        // wait, with the read-back in particular never reached.
        if carried {
            waiting.next(true);
            continue;
        }
        if once {
            return Ok(());
        }
        recorder_switch::runner::Clock::sleep_ms(&clock, waiting.next(false));
    }
}

/// A line with the time in front, because this process prints hours apart.
fn now_line(what: &str) -> String {
    format!("{}  {what}", recorder_core::time::now())
}

#[cfg(test)]
mod tests {
    use super::{banner, promotion_needed, sentence_in, without_a_sentence, Mode, Plan, PlanState};
    use serde_json::json;

    #[test]
    fn the_sentence_is_read_from_either_shape_the_engine_answers_with() {
        assert_eq!(
            sentence_in(
                &json!({"message": {"code": "completed", "message": "All 2 steps completed."}})
            ),
            Some("All 2 steps completed.".to_string())
        );
        assert_eq!(
            sentence_in(&json!({"message": "All 2 steps completed."})),
            Some("All 2 steps completed.".to_string())
        );
    }

    #[test]
    fn a_record_with_no_sentence_yet_reads_as_none_rather_than_as_an_empty_sentence() {
        assert_eq!(sentence_in(&json!({"message": null})), None);
        assert_eq!(sentence_in(&json!({"message": ""})), None);
        assert_eq!(sentence_in(&json!({"state": "completed"})), None);
    }

    #[test]
    fn with_no_sentence_the_run_is_described_without_claiming_the_control_plane_sent_none() {
        let said = without_a_sentence(&a_plan(), &PlanState::Completed);
        assert!(said.contains("The run is completed"), "{said}");
        assert!(!said.contains("sent no sentence"), "{said}");
        // Partial still names the agent, because there the operator has to act.
        assert!(
            without_a_sentence(&a_plan(), &PlanState::Partial).contains("agent/refund-bot"),
            "a partial run names the agent somebody has to see to"
        );
    }

    #[test]
    fn a_restore_does_not_announce_itself_as_a_switch_off() {
        let mut plan = a_plan();
        plan.mode = Mode::Restore;
        let said = banner(&plan);
        assert!(said.starts_with("Putting access back for"), "{said}");
        assert!(!said.contains("off."), "{said}");
        assert!(
            banner(&a_plan()).starts_with("Switching "),
            "a revoke still reads as one"
        );
    }

    #[test]
    fn a_completed_restore_is_not_told_about_a_token_it_did_not_withdraw() {
        let mut plan = a_plan();
        plan.mode = Mode::Restore;
        let said = without_a_sentence(&plan, &PlanState::Completed);
        assert!(said.contains("put back"), "{said}");
        assert!(!said.contains("can keep working"), "{said}");
    }

    fn a_plan() -> Plan {
        serde_json::from_value(json!({
            "schema": "revocation-plan/v1",
            "plan_id": "rvp_01MANXY43DPPB4JPBBEZKGT6RV",
            "tenant_id": "ten_test",
            "mode": "revoke",
            "target": { "agent_id": "spiffe://acme.example/ns/prod/agent/refund-bot" },
            "reason": "a test",
            "operator": { "subject": "00u1a9ztv2QkLmN0h7", "idp": "https://acme.okta.com" },
            "compiled_at": "2026-12-29T17:00:00.000Z",
            "not_after": "2026-12-29T17:15:00.000Z",
            "stage_order": [4],
            "stage_order_source": "default",
            "stages": []
        }))
        .expect("a plan")
    }

    #[test]
    fn a_plan_still_waiting_is_promoted_from_here() {
        assert_eq!(promotion_needed("planned"), Ok(true));
    }

    #[test]
    fn a_plan_the_console_promoted_is_carried_out_rather_than_promoted_again() {
        // The runner's session carries revocations:read and revocations:report and must
        // never carry revocations:write. Promoting again is answered 403, which reads as a
        // broken runner, and the fix that suggests itself, widening the scope, is the one
        // change that would let a stolen runner credential begin a switch-off.
        assert_eq!(promotion_needed("executing"), Ok(false));
    }

    #[test]
    fn a_settled_plan_is_never_run_again() {
        for state in ["completed", "partial", "compensated", "cancelled"] {
            let error = promotion_needed(state).expect_err("a settled plan cannot be run");
            assert!(error.contains(state), "the state is named: {error}");
            assert!(
                error.contains("switch on"),
                "and the operator is told what does put access back: {error}"
            );
        }
    }
}
