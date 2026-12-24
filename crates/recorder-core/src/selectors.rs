//! Selectors: the facets a customer declares about their own traffic, and nothing else.
//!
//! A receipt carries the names of a call's arguments and a hash of all of them together.
//! It never carries a value, which is what lets somebody hand a receipt to an outsider.
//! That also means a question like "how many of last month's refunds were over a
//! thousand pounds" cannot be answered from receipts at all, because the amount is not in
//! them.
//!
//! A selector closes that gap on the customer's terms. They declare, in their own
//! configuration, which argument may contribute a facet, what that facet is called and
//! how it is reduced on the way in. Nothing is declared by default, so a recorder that is
//! handed no selectors writes none, and the default remains that no argument reaches a
//! receipt in any form.
//!
//! The reduction is the point. `hash` and `bucket` cannot be read back to a value:
//! `bucket` answers the question above while telling a reader nothing about any single
//! refund, and `hash` lets two receipts be joined on an argument nobody can recover.
//! `prefix` and `enumerate` are partial disclosures that the customer has chosen
//! deliberately about their own data, and the configuration guide says so in those words
//! rather than leaving it to be discovered.

use hmac::{Hmac, Mac};
use serde_json::{Map, Value};
use sha2::Sha256;

/// One declared facet, already validated.
#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    /// The facet's name in `action.selectors`.
    pub name: String,
    /// A dotted path into the call's arguments, such as `amount` or `account.region`.
    pub from: String,
    pub transform: Transform,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Transform {
    /// HMAC-SHA256 under a key the customer holds. Stable for the same value, so
    /// receipts join on it, and not reversible by anybody without that key. A bare digest
    /// is deliberately not offered: a short value, an account number or an address, is
    /// guessed back from one in seconds.
    Hash { key: Vec<u8> },
    /// The first `length` characters. A partial disclosure, chosen knowingly.
    Prefix { length: usize },
    /// Which interval a number falls in, as a label. Carries no single value.
    Bucket { edges: Vec<f64> },
    /// Which of the declared values matched, or `other`.
    Enumerate { values: Vec<String> },
}

/// The facets for one call, as `action.selectors`.
///
/// Absent from the map rather than empty when the argument is not there, is not a scalar,
/// or cannot be reduced: a receipt should not record that a facet was wanted and missed.
pub fn facets(declared: &[Selector], arguments: &Value) -> Map<String, Value> {
    let mut facets = Map::new();
    for selector in declared {
        if let Some(text) = scalar_at(arguments, &selector.from) {
            if let Some(facet) = apply(&selector.transform, &text) {
                facets.insert(selector.name.clone(), Value::String(facet));
            }
        }
    }
    facets
}

/// The value at a dotted path, as text, when it is a scalar.
///
/// An object or an array is not reduced, because reducing a structure means deciding
/// which part of somebody else's data matters, and that decision is what a selector is
/// supposed to make explicit.
fn scalar_at(arguments: &Value, path: &str) -> Option<String> {
    let mut current = arguments;
    for step in path.split('.') {
        current = current.get(step)?;
    }
    match current {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn apply(transform: &Transform, value: &str) -> Option<String> {
    match transform {
        Transform::Hash { key } => {
            let mut mac = Hmac::<Sha256>::new_from_slice(key).ok()?;
            mac.update(value.as_bytes());
            let tag = mac.finalize().into_bytes();
            let mut hex = String::with_capacity(7 + tag.len() * 2);
            hex.push_str("sha256:");
            for byte in tag {
                hex.push_str(&format!("{byte:02x}"));
            }
            Some(hex)
        }
        // Characters, not bytes: a prefix counted in bytes can cut a character in half and
        // put a broken sequence in a signed record.
        Transform::Prefix { length } => Some(value.chars().take(*length).collect()),
        Transform::Bucket { edges } => {
            let number: f64 = value.trim().parse().ok()?;
            if !number.is_finite() {
                return None;
            }
            Some(bucket_label(edges, number))
        }
        Transform::Enumerate { values } => Some(match values.iter().any(|known| known == value) {
            true => value.to_string(),
            false => "other".to_string(),
        }),
    }
}

/// The label for one interval, written the way a reader would say it out loud.
fn bucket_label(edges: &[f64], number: f64) -> String {
    let tidy = |edge: f64| {
        let text = format!("{edge}");
        text.trim_end_matches(".0").to_string()
    };
    match edges.iter().position(|edge| number < *edge) {
        Some(0) => format!("<{}", tidy(edges[0])),
        Some(index) => format!("{}-{}", tidy(edges[index - 1]), tidy(edges[index])),
        None => format!(">={}", tidy(edges[edges.len() - 1])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hash_selector() -> Selector {
        Selector {
            name: "account".into(),
            from: "account_id".into(),
            transform: Transform::Hash {
                key: b"a key of at least thirty-two bytes".to_vec(),
            },
        }
    }

    #[test]
    fn nothing_is_declared_so_nothing_is_recorded() {
        let facets = facets(&[], &json!({"path": "/etc/passwd", "amount": 2500}));
        assert!(
            facets.is_empty(),
            "a selector is declared or it does not exist"
        );
    }

    #[test]
    fn a_hashed_facet_does_not_carry_the_value() {
        let arguments = json!({"account_id": "AC-91422"});
        let facets = facets(&[hash_selector()], &arguments);
        let facet = facets["account"].as_str().unwrap();
        assert!(facet.starts_with("sha256:"));
        assert_eq!(facet.len(), 7 + 64);
        assert!(!facet.contains("AC-91422"));
        assert!(!facet.contains("91422"));
    }

    #[test]
    fn the_same_value_hashes_the_same_way_so_receipts_join() {
        let first = facets(&[hash_selector()], &json!({"account_id": "AC-91422"}));
        let again = facets(&[hash_selector()], &json!({"account_id": "AC-91422"}));
        let other = facets(&[hash_selector()], &json!({"account_id": "AC-91423"}));
        assert_eq!(first["account"], again["account"]);
        assert_ne!(first["account"], other["account"]);
    }

    #[test]
    fn a_different_key_gives_a_different_facet() {
        let mut theirs = hash_selector();
        theirs.transform = Transform::Hash {
            key: b"another key of at least thirty-two".to_vec(),
        };
        let ours = facets(&[hash_selector()], &json!({"account_id": "AC-91422"}));
        let them = facets(&[theirs], &json!({"account_id": "AC-91422"}));
        assert_ne!(ours["account"], them["account"]);
    }

    #[test]
    fn a_bucket_answers_the_question_without_the_amount() {
        let declared = [Selector {
            name: "size".into(),
            from: "amount".into(),
            transform: Transform::Bucket {
                edges: vec![100.0, 1000.0],
            },
        }];
        let label = |amount: Value| {
            facets(&declared, &json!({ "amount": amount }))["size"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(label(json!(42)), "<100");
        assert_eq!(label(json!(100)), "100-1000");
        assert_eq!(label(json!(999.5)), "100-1000");
        assert_eq!(label(json!(1000)), ">=1000");
        assert_eq!(label(json!("2500")), ">=1000");
    }

    #[test]
    fn a_bucket_of_something_that_is_not_a_number_records_nothing() {
        let declared = [Selector {
            name: "size".into(),
            from: "amount".into(),
            transform: Transform::Bucket { edges: vec![10.0] },
        }];
        assert!(facets(&declared, &json!({"amount": "a lot"})).is_empty());
        assert!(facets(&declared, &json!({"amount": {"net": 4}})).is_empty());
    }

    #[test]
    fn enumerate_records_the_declared_value_or_other() {
        let declared = [Selector {
            name: "region".into(),
            from: "account.region".into(),
            transform: Transform::Enumerate {
                values: vec!["eu".into(), "us".into()],
            },
        }];
        let facets_for = |region: &str| {
            facets(&declared, &json!({"account": {"region": region}}))["region"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(facets_for("eu"), "eu");
        assert_eq!(facets_for("ap-south-1"), "other");
    }

    #[test]
    fn a_prefix_is_counted_in_characters() {
        let declared = [Selector {
            name: "head".into(),
            from: "path".into(),
            transform: Transform::Prefix { length: 4 },
        }];
        let facets = facets(&declared, &json!({"path": "/€uro/ledger.csv"}));
        assert_eq!(facets["head"], json!("/€ur"));
    }

    #[test]
    fn an_argument_that_is_not_there_records_nothing() {
        let facets = facets(&[hash_selector()], &json!({"other": "value"}));
        assert!(
            facets.is_empty(),
            "a facet that was wanted and missed is not a finding"
        );
    }
}
