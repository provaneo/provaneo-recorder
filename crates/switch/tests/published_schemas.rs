//! What we publish has to allow what we emit.
//!
//! The schemas in `schema/` are the copies published in the contract folder, and three
//! other teams validate against them. Twice now a value the runner really emits was
//! missing from the schema for it, and both times every suite was green: nothing read the
//! schemas at all. These tests read them.
//!
//! They do not validate a whole document, which would need a JSON Schema library. They
//! answer the narrower question that was wrong both times: can this schema accept every
//! value our own types can produce?

use serde_json::Value;
use std::fs;
use std::path::Path;

/// The published digests, which the contract folder, this crate and switch-core all carry
/// the same copy of. A schema changes in all three places in one pass, or this fails and
/// says which copy moved. A sentence in the contract asking for that was not enough: the
/// two schema faults of 25 December both came from copies nobody compared.
const PUBLISHED: &[(&str, &str)] = &[
    (
        "connector-capability-v1.schema.json",
        "10e1ad58234020b6d5930fea7cb8703e1bbeb4a4ccfb31b577e0abadea877895",
    ),
    (
        "revocation-plan-v1.schema.json",
        "a8a68ff0689b3c7e55a0e4379f45da1ad879b091ab334264d2d8cc6eedb4e20f",
    ),
    (
        "revocation-step-result-v1.schema.json",
        "fc83a7ed9d112cd26462ae54b5a76767ba0eae00244665757ee0b05818561e15",
    ),
];

#[test]
fn the_vendored_schemas_are_the_published_ones() {
    use sha2::{Digest, Sha256};
    let mut moved = Vec::new();
    for (name, expected) in PUBLISHED {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("schema")
            .join(name);
        let bytes = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let digest = format!("{:x}", Sha256::digest(&bytes));
        if digest != *expected {
            moved.push(format!("{name}: {digest}"));
        }
    }
    assert!(
        moved.is_empty(),
        "these copies differ from the published schemas. Change the contract folder, \
         switch-core/schema and this one together, then update the digests in both \
         suites: {moved:?}"
    );
}

fn schema(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("schema")
        .join(name);
    let text = fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "{} is published in the contract folder and vendored here: {error}",
            path.display()
        )
    });
    serde_json::from_str(&text).expect("the published schema is not valid JSON")
}

/// Every `enum` list anywhere in the document, so a value can be looked for without
/// naming the path to the keyword that holds it.
fn enums(value: &Value, found: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(members) => {
            if let Some(Value::Array(list)) = members.get("enum") {
                found.push(
                    list.iter()
                        .filter_map(|item| item.as_str().map(String::from))
                        .collect(),
                );
            }
            for member in members.values() {
                enums(member, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| enums(item, found)),
        _ => {}
    }
}

fn allows(document: &Value, value: &str) -> bool {
    let mut found = Vec::new();
    enums(document, &mut found);
    found
        .iter()
        .any(|list| list.iter().any(|entry| entry == value))
}

fn serialised<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .unwrap()
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_step_result_schema_allows_every_compensation_state() {
    use recorder_switch::result::CompensationState;
    let document = schema("revocation-step-result-v1.schema.json");
    let mut missing = Vec::new();
    for state in [
        CompensationState::Succeeded,
        CompensationState::Failed,
        CompensationState::NotNeeded,
        CompensationState::NotDeclared,
    ] {
        let name = serialised(&state);
        if !allows(&document, &name) {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "the runner records these compensation states and the published schema refuses them: {missing:?}"
    );
}

#[test]
fn the_step_result_schema_allows_every_step_state_and_reason() {
    use recorder_switch::{Reason, StepState};
    let document = schema("revocation-step-result-v1.schema.json");
    let mut missing = Vec::new();
    for state in [
        StepState::Pending,
        StepState::Running,
        StepState::Succeeded,
        StepState::Skipped,
        StepState::Failed,
        StepState::Cancelled,
    ] {
        let name = serialised(&state);
        if !allows(&document, &name) {
            missing.push(name);
        }
    }
    for reason in [
        Reason::RateLimited,
        Reason::NotPermitted,
        Reason::TargetAbsent,
        Reason::EstateUnreachable,
        Reason::Conflict,
        Reason::InvalidRequest,
        Reason::ExpiredPlan,
        Reason::NoCredential,
        Reason::Internal,
    ] {
        let name = serialised(&reason);
        if !allows(&document, &name) {
            missing.push(name);
        }
    }
    assert!(
        missing.is_empty(),
        "published schema refuses values the runner emits: {missing:?}"
    );
}

#[test]
fn the_capability_schema_allows_every_status_and_probe_state() {
    let document = schema("connector-capability-v1.schema.json");
    for status in ["available", "coming_soon"] {
        assert!(
            allows(&document, status),
            "capability schema refuses status {status}"
        );
    }
    let result = schema("revocation-step-result-v1.schema.json");
    for state in [
        "confirmed_absent",
        "still_present",
        "unavailable",
        "not_supported",
    ] {
        assert!(
            allows(&result, state),
            "step result schema refuses probe state {state}"
        );
    }
}

#[test]
fn every_connector_we_ship_declares_a_status_the_schema_allows() {
    let document = schema("connector-capability-v1.schema.json");
    for connector in recorder_switch::connectors::all() {
        let capability = serde_json::to_value(connector.declaration()).unwrap();
        let status = capability["status"]
            .as_str()
            .expect("a capability declares its status");
        assert!(
            allows(&document, status),
            "{} declares status {status}, which the published schema refuses",
            capability["connector"]
        );
    }
}
