//! A receipt in plain words, for somebody who is not an engineer.
//!
//! The receipt itself is the record and does not change here. This only reads one and says
//! what it says, in sentences, including the three things it cannot say: the person was
//! declared and not authenticated, an observed rule stopped nothing, and the recorder puts
//! no value a call passed into a receipt on its own.

use receipt_core::verify;
use serde_json::Value;

const WIDTH: usize = 84;

/// Prints the receipt as prose. `report` is the result of checking it, when it was checked.
pub fn print(receipt: &Value, report: Option<&verify::Report>) {
    let get = |path: &[&str]| -> Option<&Value> {
        let mut at = receipt;
        for key in path {
            at = at.get(key)?;
        }
        Some(at)
    };
    let text =
        |path: &[&str]| -> Option<String> { get(path).and_then(Value::as_str).map(str::to_string) };

    // When the checks fail, the warning goes FIRST. Everything below it describes what the
    // receipt claims, and somebody reading top to bottom must know before they read a word
    // of it that the claims are not backed by the signature.
    if let Some(report) = report {
        if !report.passed() {
            para(&warning(report));
        }
    }

    println!("{}", heading(receipt));
    println!();

    // The recorder's own note of how it was set up is not an action by an agent, and
    // reading it as one produces nonsense: an agent called provaneo-recorder that ran a
    // tool called configuration.
    if text(&["action", "protocol"]).as_deref() == Some("provaneo.recorder/v1") {
        para(&setup(receipt));
        if let Some(report) = report {
            para(&genuine(report));
        }
        return;
    }

    para(&what_happened(receipt));
    para(&who_asked(receipt));
    if let Some(sentence) = owner(receipt) {
        para(&sentence);
    }
    para(&rules(receipt));

    if let Some(sentence) = delegation(receipt) {
        para(&sentence);
    }
    let facets = declared_facets(receipt);
    if let Some(sentence) = hidden_values(receipt, facets.is_some()) {
        para(&sentence);
    }
    if let Some(sentence) = facets {
        para(&sentence);
    }
    if let Some(report) = report {
        para(&genuine(report));
    }

    println!("The codes behind each of those sentences:");
    println!();
    let row = |label: &str, value: Option<String>| {
        if let Some(value) = value {
            println!("  {label:<16}{value}");
        }
    };
    row("receipt", text(&["receipt_id"]));
    row("sequence", get(&["sequence"]).map(ToString::to_string));
    row("tool", text(&["action", "tool"]));
    row("protocol", text(&["action", "protocol"]));
    row("values", text(&["action", "params_hash"]));
    row(
        "facets",
        get(&["action", "selectors"])
            .and_then(Value::as_object)
            .map(|facets| {
                facets
                    .iter()
                    .filter_map(|(name, value)| {
                        value.as_str().map(|value| format!("{name}={value}"))
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|joined| !joined.is_empty()),
    );
    row("outcome", text(&["outcome", "status"]));
    row("error", text(&["outcome", "error_class"]));
    row("decision", text(&["policy", "decision"]));
    row(
        "rule",
        get(&["policy", "matched"])
            .and_then(Value::as_array)
            .map(|rules| {
                rules
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|joined| !joined.is_empty()),
    );
    row("task", text(&["invocation", "task_id"]));
    row("signed with", text(&["signature", "key_id"]));
}

/// The first receipt of every run: not an action, but the choices in force while the rest
/// of the run was recorded. Worth reading, because they decide what the other receipts mean.
fn setup(receipt: &Value) -> String {
    let selectors = receipt
        .get("action")
        .and_then(|a| a.get("selectors"))
        .cloned()
        .unwrap_or(Value::Null);
    let pick = |key: &str| -> Option<&str> { selectors.get(key).and_then(Value::as_str) };

    let mut sentence = String::from(
        "This is not an action. It is the recorder writing down how it was set up, at the \
         start of a run, so that the receipts after it can be read against the choices that \
         were in force.",
    );

    if let Some(shape) = pick("shape") {
        sentence.push(' ');
        sentence.push_str(match shape {
            "tap" => "It was running as a tap, which forwards every call and can never refuse one.",
            "gateway" => {
                "It was running as a gateway, which the calls were sent to rather than \
                 passing it on the way, so unlike a tap it could refuse one."
            }
            "sidecar" => "It was running as a sidecar.",
            _ => "Its shape is recorded below.",
        });
    }
    if pick("policy_mode") == Some("observed") {
        sentence.push(' ');
        sentence.push_str(
            "Rules were in observed mode, which watches and never intervenes, so nothing in \
             this run was blocked by them.",
        );
    }
    if pick("fail_mode") == Some("failclosed") {
        sentence.push(' ');
        sentence.push_str(
            "Its fail mode was closed, so a call your rules could not be evaluated for was \
             refused rather than let through.",
        );
    }
    match pick("overflow") {
        Some("dropnewest") => sentence.push_str(
            " If the store had filled up, the oldest receipts would have been kept and new \
             ones lost.",
        ),
        Some("dropoldest") => sentence.push_str(
            " If the store had filled up, recording would have continued and the oldest \
             receipts would have been lost.",
        ),
        Some("stop") => sentence.push_str(if pick("shape") == Some("tap") {
            " If the store had filled up, recording would have stopped altogether. A tap \
             cannot refuse a call, so the traffic itself would have carried on."
        } else {
            " If the store had filled up, recording would have stopped altogether and this \
             recorder would have refused calls rather than let them past unrecorded."
        }),
        _ => {}
    }
    let declared: Vec<&str> = selectors
        .get("selectors_declared")
        .and_then(Value::as_array)
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    match declared.len() {
        0 => sentence.push_str(
            " No facts were declared about the contents of calls, so none of the receipts in \
             this run says anything about what a call was passed.",
        ),
        n => sentence.push_str(&format!(
            " {} declared about the contents of calls, each worked out from one argument and \
             recorded as a facet on every receipt in this run: {}. The name before the colon \
             is the facet, and the word after it is how the value was reduced on the way in.",
            match n {
                1 => "One fact was".to_string(),
                n => format!("{n} facts were"),
            },
            declared.join(", ")
        )),
    }
    sentence
}

fn heading(receipt: &Value) -> String {
    let at = receipt
        .get("issued_at")
        .and_then(Value::as_str)
        .map(when)
        .unwrap_or_else(|| "an unrecorded time".into());
    match receipt.get("sequence").and_then(Value::as_u64) {
        Some(n) => format!("Receipt {n} of this chain, written at {at}."),
        None => format!("This receipt was written at {at}."),
    }
}

/// `2026-12-23T18:46:35.435Z` becomes `18:46 UTC on 23 December 2026`. The receipt's own
/// text is returned unchanged if it is not the shape the format requires, because guessing
/// at a timestamp in a record is worse than showing it as it stands.
fn when(stamp: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let bytes = stamp.as_bytes();
    if bytes.len() < 16 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return stamp.to_string();
    }
    let (year, month, day) = (&stamp[0..4], &stamp[5..7], &stamp[8..10]);
    let clock = &stamp[11..16];
    let Ok(month) = month.parse::<usize>() else {
        return stamp.to_string();
    };
    let Some(name) = MONTHS.get(month.wrapping_sub(1)) else {
        return stamp.to_string();
    };
    let day = day.trim_start_matches('0');
    format!("{clock} UTC on {day} {name} {year}")
}

fn what_happened(receipt: &Value) -> String {
    // The subject of the sentence, whole. A receipt that names no agent must not read as
    // "The agent An agent": it gets a sentence that is true without a name.
    let agent = match receipt
        .get("agent")
        .and_then(|a| a.get("name"))
        .and_then(Value::as_str)
    {
        Some(name) => format!("The agent {name}"),
        None => "An agent whose name was not recorded".to_string(),
    };
    let tool = receipt
        .get("action")
        .and_then(|a| a.get("tool"))
        .and_then(Value::as_str);
    // An MCP receipt names a server; an A2A one names the agent it handed the work to.
    let server = receipt
        .get("action")
        .and_then(|a| a.get("resource"))
        .and_then(|r| r.get("server").or_else(|| r.get("agent")))
        .and_then(Value::as_str);

    let mut sentence = match (tool, server) {
        (Some(tool), Some(server)) => {
            format!("{agent} asked {server} to run {tool}.")
        }
        (Some(tool), None) => format!("{agent} ran {tool}."),
        (None, Some(server)) => format!("{agent} called {server}."),
        (None, None) => format!("{agent} made a call."),
    };

    let outcome = receipt.get("outcome");
    let status = outcome
        .and_then(|o| o.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let error_class = outcome
        .and_then(|o| o.get("error_class"))
        .and_then(Value::as_str);
    sentence.push(' ');
    sentence.push_str(match (status, error_class) {
        ("succeeded", _) => "It worked.",
        ("failed", Some("tool_error")) => {
            "The call went through and the tool itself reported that it failed, so whatever \
             was asked for did not happen."
        }
        ("failed", Some("jsonrpc_error")) => {
            "The server refused the call and returned an error, so it did not happen."
        }
        ("failed", Some("http_error")) => {
            "The server answered with an error, so the call did not happen."
        }
        ("failed", Some("refused_by_policy")) => {
            "It never reached the server: your own rule refused it, and this is the record \
             of the refusal."
        }
        ("failed", Some("task_failed")) => {
            "The agent it was handed to took the task on and reported that it failed, so \
             whatever was asked for did not happen."
        }
        ("failed", Some("task_rejected")) => {
            "The agent it was handed to refused the task outright, so it never started."
        }
        ("failed", Some("task_canceled")) => {
            "The task was cancelled. Anything done before that point is not recorded here."
        }
        ("failed", _) => "It did not work.",
        ("unknown", Some("no_response_observed")) => {
            "No answer to it was ever seen, so whether it happened is not known. The \
             recorder records that rather than guessing either way."
        }
        ("unknown", Some("malformed_response")) => {
            "The answer could not be read, so whether it happened is not known."
        }
        ("unknown", Some("task_not_terminal")) => {
            "The task was still running when the answer came back, so this receipt cannot \
             say how it ended. How it ended, if it was recorded at all, is in a later one."
        }
        ("unknown", Some("answer_above_cap")) => {
            "It was answered, and the answer was larger than the recorder reads, which is \
             what a tool returning a file looks like. The call is recorded; how it ended \
             is not, and the recorder says so rather than calling it a success."
        }
        ("unknown", Some("stream_ended_without_response")) => {
            "The answer came back as a stream, and the stream ended before any result \
             did, so whether it happened is not known."
        }
        ("unknown", Some("stream_carried_no_events")) => {
            "The answer came back as a stream that carried nothing at all, so whether it \
             happened is not known."
        }
        ("unknown", Some("task_state_unrecognised")) => {
            "The agent reported a state this recorder does not know, so whether it happened \
             is not known. The state itself is recorded as it was given."
        }
        _ => "Whether it worked is not recorded.",
    });

    if let Some(ms) = outcome
        .and_then(|o| o.get("latency_ms"))
        .and_then(Value::as_u64)
    {
        sentence.push(' ');
        sentence.push_str(&match ms {
            0 => "It took less than a millisecond.".to_string(),
            1 => "It took a millisecond.".to_string(),
            ms if ms < 1000 => format!("It took {ms} milliseconds."),
            ms => format!("It took {}.{} seconds.", ms / 1000, (ms % 1000) / 100),
        });
    }
    sentence
}

fn who_asked(receipt: &Value) -> String {
    let principal = receipt.get("principal");
    let kind = principal
        .and_then(|p| p.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("system");
    let subject = principal
        .and_then(|p| p.get("subject"))
        .and_then(Value::as_str);

    // Where the declaration came from, when the record says. It is still a declaration:
    // naming its source makes that clearer, never weaker.
    let source = match (
        principal
            .and_then(|p| p.get("declared_by"))
            .and_then(Value::as_str),
        principal.and_then(|p| p.get("idp")).and_then(Value::as_str),
    ) {
        (Some(from), _) => format!(
            " The name came with the request itself, as {from}, which means the caller said \
             it and nothing verified it."
        ),
        (None, Some(idp)) => format!(
            " The caller said the name came from {idp}. That is the caller's word for where \
             it came from, recorded as given."
        ),
        (None, None) => String::new(),
    };

    match (kind, subject) {
        ("human", Some(name)) => format!(
            "It was acting for {name}, a person. That name was declared, and nothing \
             anywhere in the chain checked it, so it tells you who was named rather than \
             who was at the keyboard.{source}"
        ),
        ("human", None) => "It was acting for a person, but no name was recorded.".to_string(),
        ("scheduled", _) => {
            let who = subject.unwrap_or("a schedule");
            format!("Nobody asked for this at the time: it ran on a schedule, recorded as {who}.")
        }
        (_, Some(name)) => format!(
            "No person is named. It was recorded as acting for the system {name}, which \
             means a person may have set it going earlier, and this record cannot say who."
        ),
        _ => "No person is named. Nothing recorded who the agent was acting for, which the \
              receipt states plainly rather than filling in a name that was never given."
            .to_string(),
    }
}

/// Who was declared answerable for the agent, where anybody said.
///
/// It is written in the recorder's own configuration and copied into the receipt, so it
/// carries exactly the weight of the person who wrote that file, which is the same weight
/// the declared principal carries and no more. An absent owner is said plainly rather than
/// left for the reader to notice, because "nobody was named" is itself worth reading.
fn owner(receipt: &Value) -> Option<String> {
    let owner = receipt.get("owner").and_then(Value::as_str)?;
    Some(format!(
        "{owner} was named as answerable for this agent. That name was written in the \
         recorder's own setup and copied into the receipt: it says who was declared \
         responsible, not who approved this action, knew of it, or could have stopped it."
    ))
}

fn rules(receipt: &Value) -> String {
    let policy = receipt.get("policy");
    let decision = policy
        .and_then(|p| p.get("decision"))
        .and_then(Value::as_str)
        .unwrap_or("not_evaluated");
    let reason = policy
        .and_then(|p| p.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let observed = policy.and_then(|p| p.get("mode")).and_then(Value::as_str) == Some("observed");
    // The decision alone cannot say what happened to a call nobody evaluated. Refused and
    // forwarded are both `not_evaluated`, and only the outcome's code tells them apart, so
    // this view read the two the same way and told the reader of a refused call that
    // nothing had been blocked. It had been: the gateway answered 413 and the server never
    // saw it. Whoever reads this view is the person least able to catch that from the
    // fields underneath, which is what made it worth a release of its own.
    let code = receipt
        .get("outcome")
        .and_then(|o| o.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("");
    // `matched` holds the rule ids the bundle's author wrote, which is the first thing
    // anybody asks after a decision. It is a list, and may be empty.
    let matched: Vec<&str> = policy
        .and_then(|p| p.get("matched"))
        .and_then(Value::as_array)
        .map(|rules| rules.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let rule = match matched.len() {
        0 => None,
        1 => Some(matched[0].to_string()),
        _ => Some(matched.join(" and ")),
    };
    let obligations: Vec<&str> = policy
        .and_then(|p| p.get("obligations"))
        .and_then(|o| o.as_array())
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    // Ahead of the decision, deliberately. The body was never read, so there was nothing
    // to evaluate, and only the outcome's code says which way the call then went. Reading
    // the decision first is what produced "nothing was blocked" for a call the gateway had
    // refused with a 413. This view also reads receipts written by other software and by
    // later versions, so the code decides here even where the decision disagrees with it.
    // Both sentences lead with the body being too large, because that is the reason for
    // everything else on the receipt and neither sentence used to say it.
    match code {
        "refused_body_above_cap" => {
            return "This call was larger than the recorder reads, so your rules could not \
                    be evaluated for it, and your settings say to refuse what cannot be \
                    evaluated. The call was refused and never reached the server."
                .to_string();
        }
        "forwarded_body_above_cap" => {
            return "This call was larger than the recorder reads, so your rules could not \
                    be evaluated for it, and your settings say to let through what cannot \
                    be evaluated. The call went to the server and nothing was blocked."
                .to_string();
        }
        _ => {}
    }

    match decision {
        "allow" => match rule {
            Some(rule) => format!("Your own rules allowed it, by the rule named {rule}."),
            None => "Your own rules allowed it.".to_string(),
        },
        "allow_with_obligations" => {
            let named = match (rule, obligations.is_empty()) {
                (Some(rule), false) => format!(
                    "Your own rules allowed it, by the rule named {rule}, on these \
                     conditions: {}.",
                    obligations.join(", ")
                ),
                (Some(rule), true) => {
                    format!("Your own rules allowed it on conditions, by the rule named {rule}.")
                }
                (None, false) => format!(
                    "Your own rules allowed it on these conditions: {}.",
                    obligations.join(", ")
                ),
                (None, true) => "Your own rules allowed it on conditions.".to_string(),
            };
            format!(
                "{named} The conditions are recorded here and nothing more: meeting them is \
                 somebody else's job, and this receipt cannot say whether anybody did."
            )
        }
        "deny" => {
            let named = match rule {
                Some(rule) => {
                    format!("Your own rules refused this call, by the rule named {rule}.")
                }
                None => "Your own rules refused this call. No rule of yours matched it, so \
                         the bundle's own default decided, and your default is to refuse."
                    .to_string(),
            };
            if observed {
                format!(
                    "{named} The rules were running in observed mode, which watches and \
                     never intervenes, so nothing was stopped: the call went ahead and this \
                     records that your rules would have refused it."
                )
            } else {
                format!("{named} The call was refused before it reached the server.")
            }
        }
        _ => match reason {
            "no_bundle_configured" => {
                "No rules were set up, so nothing was evaluated and nothing was blocked. \
                 This receipt records what happened, not whether it was allowed."
                    .to_string()
            }
            "not_a_protocol_action" => {
                "This is the recorder's own note of how it was set up, not an action by an \
                 agent, so there was nothing for your rules to judge."
                    .to_string()
            }
            "bundle_unreadable" => {
                "Your rules could not be read at the time, so nothing was evaluated. The \
                 call was not blocked, and that is recorded rather than hidden."
                    .to_string()
            }
            _ => "Your rules were not evaluated for this call, so nothing was blocked.".to_string(),
        },
    }
}

fn delegation(receipt: &Value) -> Option<String> {
    let chain = receipt
        .get("invocation")
        .and_then(|i| i.get("chain"))
        .and_then(Value::as_array)?;
    if chain.len() < 2 {
        return None;
    }
    // An actor is recorded as `mcp-client:name` or `a2a-agent:name`. The prefix says which
    // protocol it spoke, which the protocol line below already says.
    let names: Vec<&str> = chain
        .iter()
        .filter_map(|hop| hop.get("actor").and_then(Value::as_str))
        .map(|actor| actor.split_once(':').map_or(actor, |(_, name)| name))
        .collect();
    let task = receipt
        .get("invocation")
        .and_then(|i| i.get("task_id"))
        .and_then(Value::as_str);
    let step = match (names.first(), names.get(1)) {
        // The task id is bracketed rather than run into the sentence, because a live
        // handover carries a UUID and a sentence that swallows one is unreadable.
        (Some(caller), Some(callee)) => match task {
            Some(task) => {
                format!("{caller} handed this to {callee}, both working on one task ({task}).")
            }
            None => format!("{caller} handed this to {callee}."),
        },
        _ => format!("It was handed on: {}.", names.join(", then ")),
    };
    Some(format!(
        "{step} A receipt covers one handover, the one its own recorder watched, so if this \
         is a step in a longer chain the steps before and after it are other receipts. \
         Joining them shows a gap where a step was never recorded, rather than filling it in."
    ))
}

/// The facets whoever set the recorder up asked it to record about this call.
///
/// Printed separately from the arguments, and after them, because they are the one thing
/// in a receipt that is derived from a value rather than observed on the wire. A reader
/// who has just been told that no value is in the receipt is owed the exception in the
/// same breath, including where to find out how each facet was worked out.
fn declared_facets(receipt: &Value) -> Option<String> {
    let facets = receipt.get("action")?.get("selectors")?.as_object()?;
    let listed: Vec<String> = facets
        .iter()
        .filter_map(|(name, value)| value.as_str().map(|value| format!("{name} is {value}")))
        .collect();
    if listed.is_empty() {
        return None;
    }
    let joined = match listed.len() {
        1 => listed[0].clone(),
        _ => format!(
            "{} and {}",
            listed[..listed.len() - 1].join(", "),
            listed[listed.len() - 1]
        ),
    };
    Some(format!(
        "Whoever set this recorder up also asked it to record {} about this call, worked out \
         from what the call passed: {joined}. A facet can hold part of a value, or the value \
         itself where it matches a list the configuration gives, so this is the one place a \
         receipt carries anything a call passed. Which argument each one comes from, and \
         how it was worked out, is written in the configuration receipt at \
         the start of the run, so a reader can see what was declared without being told.",
        match listed.len() {
            1 => "one fact".to_string(),
            n => format!("{n} facts"),
        }
    ))
}

/// What the call passed, and what the receipt does and does not hold of it.
///
/// `declared` says whether the next paragraph will name facets. It changes the sentence
/// because a facet can be part of a value: `prefix` keeps the first characters of one and
/// `enumerate` keeps it whole when it matches a declared list. Saying the values are never
/// in a receipt would then be false in the one receipt where it matters, so where facets
/// exist this paragraph names the exception rather than denying it.
fn hidden_values(receipt: &Value, declared: bool) -> Option<String> {
    let action = receipt.get("action")?;
    let names: Vec<&str> = action
        .get("argument_names")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let fingerprinted = action.get("params_hash").is_some();
    if names.is_empty() && !fingerprinted {
        return None;
    }

    let (listed, those) = match names.len() {
        0 => {
            return Some(if declared {
                "What was passed to the tool is not in this receipt, apart from the facts \
                 named in the paragraph below. There is also a fingerprint of it, which can \
                 confirm a value somebody already has and can never reveal one."
                    .to_string()
            } else {
                "What was passed to the tool is not in this receipt. Only a fingerprint of it \
                 is, which can confirm a value somebody already has and can never reveal one."
                    .to_string()
            })
        }
        1 => (format!("one thing, called {}", names[0]), "that was"),
        _ => (
            format!(
                "{} things, called {} and {}",
                names.len(),
                names[..names.len() - 1].join(", "),
                names[names.len() - 1]
            ),
            "those were",
        ),
    };
    Some(if declared {
        format!(
            "The call passed {listed}. What {those} set to is not in this receipt, apart \
             from the facts whoever set this recorder up asked for, which are in the \
             paragraph below. The recorder puts no value in a receipt on its own. The \
             fingerprint below can confirm a value somebody already has, and can never \
             reveal one."
        )
    } else {
        format!(
            "The call passed {listed}. What {those} set to is not in this receipt: the \
             recorder puts no value in a receipt on its own, so this cannot tell you which \
             file, which account or how much. The fingerprint below can confirm a value \
             somebody already has, and can never reveal one."
        )
    })
}

/// The banner for a receipt that failed its checks, and the first thing printed.
fn warning(report: &verify::Report) -> String {
    let failed: Vec<&str> = report
        .checks
        .iter()
        .filter(|c| matches!(c.verdict.as_str(), "invalid" | "broken" | "differs"))
        .map(|c| c.name)
        .collect();
    let detail = if failed.is_empty() {
        "One of the checks on it did not pass.".to_string()
    } else {
        format!("What failed: {}.", failed.join(", "))
    };
    format!(
        "DO NOT TRUST WHAT FOLLOWS. This receipt did not pass its own checks, so the \
         sentences below describe what it claims rather than what can be shown to have \
         happened. {detail}"
    )
}

fn genuine(report: &verify::Report) -> String {
    let verdict = |name: &str| -> Option<&str> {
        report
            .checks
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.verdict.as_str())
    };
    let signature = verdict("signature").unwrap_or("not checked");
    let chain = verdict("chain").unwrap_or("not checked");

    let first = match signature {
        "valid" => "Nothing in this receipt has been changed since it was signed.",
        "invalid" => {
            "WARNING. This receipt does not match its own signature, so something in it has \
             been changed since it was written. Do not rely on anything above."
        }
        _ => {
            "Whether this receipt is unchanged since it was signed could not be checked, so \
             nothing above is confirmed."
        }
    };
    let second = match chain {
        "contiguous" => {
            " It also sits in an unbroken run with the receipts around it, so none between \
             them has been removed."
        }
        "broken" => {
            " The run it sits in is broken, which means a receipt between these has been \
             removed or altered."
        }
        _ => {
            " The receipts around it were not looked at, so this says nothing about whether \
             any were removed."
        }
    };
    format!("{first}{second}")
}

fn para(text: &str) {
    for line in wrap(text, WIDTH) {
        println!("{line}");
    }
    println!();
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod every_pair {
    use super::rules;
    use serde_json::json;

    /// Did the call reach the server? This is the only question the sentence can get
    /// wrong, and it is decided by three fields rather than by the decision alone: a
    /// refusal in observed mode stops nothing, and a call too large to read is refused or
    /// forwarded according to the fail mode, with the same decision either way.
    /// The outcome's code reports what HAPPENED to the call; the decision reports what the
    /// rules said about it. Where the two are both present the code wins, because a rule
    /// cannot have been applied to a body nobody read. The recorder itself never writes
    /// those pairs together, but this view reads receipts from other software too.
    fn reached_the_server(decision: &str, observed: bool, code: &str) -> bool {
        match code {
            "refused_body_above_cap" => false,
            "forwarded_body_above_cap" => true,
            _ => !(decision == "deny" && !observed),
        }
    }

    fn receipt(
        decision: &str,
        reason: &str,
        mode: &str,
        code: &str,
        status: &str,
    ) -> serde_json::Value {
        json!({
            "policy": {
                "decision": decision,
                "reason": reason,
                "mode": mode,
                "matched": ["rules.a-named-rule"],
                "obligations": ["a condition"],
            },
            "outcome": { "status": status, "code": code },
        })
    }

    /// Every combination the recorder can write, and one question asked of each: does the
    /// sentence agree with the receipt about whether the call was stopped? A reader of
    /// this view cannot check the fields underneath, so a sentence that contradicts them
    /// is worse than no sentence.
    #[test]
    fn no_sentence_contradicts_its_own_receipt() {
        let decisions = [
            "allow",
            "allow_with_obligations",
            "deny",
            "not_evaluated",
            "an_unknown_decision",
        ];
        let reasons = [
            "",
            "no_bundle_configured",
            "not_a_protocol_action",
            "bundle_unreadable",
            "the body was larger than this gateway reads, so no rule saw it",
        ];
        let modes = ["enforced", "observed"];
        let codes = [
            "",
            "refused_body_above_cap",
            "forwarded_body_above_cap",
            "upstream_error",
        ];
        let statuses = ["succeeded", "failed", "unknown"];

        let stopped_words = ["was refused", "never reached", "refused before it reached"];
        let went_words = [
            "nothing was blocked",
            "nothing was stopped",
            "went to the server",
            "the call went ahead",
        ];

        let mut checked = 0;
        for decision in decisions {
            for reason in reasons {
                for mode in modes {
                    for code in codes {
                        for status in statuses {
                            let said = rules(&receipt(decision, reason, mode, code, status));
                            let reached = reached_the_server(decision, mode == "observed", code);
                            for word in stopped_words {
                                assert!(
                                    !(reached && said.contains(word)),
                                    "the call reached the server and the sentence says \
                                     {word:?}: decision {decision}, reason {reason:?}, \
                                     mode {mode}, code {code:?}, status {status}\n{said}"
                                );
                            }
                            for word in went_words {
                                assert!(
                                    !(!reached && said.contains(word)),
                                    "the call was stopped and the sentence says {word:?}: \
                                     decision {decision}, reason {reason:?}, mode {mode}, \
                                     code {code:?}, status {status}\n{said}"
                                );
                            }
                            assert!(
                                said.ends_with('.'),
                                "a sentence ends in a full stop: {said}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 600, "every combination was asked");
    }

    /// The two sentences this release exists for, in full, because the fault was not that
    /// a word was missing but that the whole sentence was the wrong way round.
    #[test]
    fn a_call_too_large_to_read_says_which_way_it_went() {
        let refused = rules(&receipt(
            "not_evaluated",
            "the body was larger than this gateway reads, so no rule saw it",
            "enforced",
            "refused_body_above_cap",
            "failed",
        ));
        assert!(
            refused.contains("larger than the recorder reads")
                && refused.contains("refused and never reached the server"),
            "{refused}"
        );
        assert!(!refused.contains("nothing was blocked"), "{refused}");

        let forwarded = rules(&receipt(
            "not_evaluated",
            "the body was larger than this gateway reads, so no rule saw it",
            "enforced",
            "forwarded_body_above_cap",
            "unknown",
        ));
        assert!(
            forwarded.contains("larger than the recorder reads")
                && forwarded.contains("went to the server and nothing was blocked"),
            "{forwarded}"
        );
    }
}
