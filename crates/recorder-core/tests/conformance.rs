//! Adapter conformance. Each fixture is a recorded exchange and the record the adapter
//! is expected to produce from it, compared as canonical bytes.
//!
//! The point of comparing canonical bytes rather than fields is that a change which
//! alters the record at all shows up here, as a diff in a repository, rather than later
//! as a customer asking why two receipts for the same call do not match.
//!
//! Regenerating is deliberate and loud: set PROVANEO_FIXTURES_WRITE=1, read the diff,
//! commit it. A fixture that changes silently is not a fixture.

use recorder_core::capture::{as_record, Deployment, Entry};
use serde_json::{json, Value};

fn canonical(value: &Value) -> String {
    String::from_utf8(receipt_core::jcs::canonicalize(value)).expect("canonical form is UTF-8")
}

#[test]
fn every_fixture_produces_the_record_recorded_beside_it() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let mut paths: Vec<std::path::PathBuf> = Vec::new();
    for protocol in read_dir(&root) {
        if protocol.is_dir() {
            paths.extend(
                read_dir(&protocol)
                    .into_iter()
                    .filter(|p| p.extension().is_some_and(|x| x == "json")),
            );
        }
    }
    paths.sort();
    assert!(paths.len() >= 8, "only {} fixtures found", paths.len());

    let fallback = json!({ "type": "system" });
    for path in paths {
        let text = std::fs::read_to_string(&path).expect("fixture readable");
        let entry = Entry::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let produced = as_record(
            &entry
                .observe(&Deployment {
                    principal: &fallback,
                    estate: "example-estate",
                    // A fixture states the record a capture must produce, and a declared
                    // facet is the customer's own addition to it, so these run with none.
                    selectors: &[],
                })
                .unwrap_or_else(|e| panic!("{}: {e}", path.display())),
        );

        if std::env::var("PROVANEO_FIXTURES_WRITE").as_deref() == Ok("1") {
            let mut updated: Value = serde_json::from_str(&text).expect("fixture parses");
            updated["expected"] = produced.clone();
            std::fs::write(
                &path,
                serde_json::to_string_pretty(&updated).expect("fixture serialises") + "\n",
            )
            .expect("fixture writable");
        }

        let fixture: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture readable"))
                .expect("fixture parses");
        assert_eq!(
            canonical(&produced),
            canonical(&fixture["expected"]),
            "{} produced a different record",
            path.display()
        );
    }
}

fn read_dir(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect()
}
