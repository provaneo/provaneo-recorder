//! A bundle: the customer's rules, their entity schema, an identifier and a version,
//! with a digest over the lot.
//!
//! Bundles are static files. There is no database read in the hot path and no bundle
//! this project ships: the engine is ours, the rules are theirs. The digest of the
//! bundle goes into every receipt it decided, so a decision can be reproduced later
//! against the exact rules that made it.

use cedar_policy::{PolicyId, PolicySet, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::str::FromStr;

pub const SCHEMA: &str = "policy-bundle/v1";

/// What happens to an action no rule matched. The customer sets this, and the two
/// values are the only honest ones: refuse it, or record that nobody decided. There is
/// no implicit allow, here or anywhere else in this product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Default_ {
    Deny,
    NotEvaluated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub bundle_id: String,
    pub version: String,
    /// No default in the file format either: an absent value is a refusal to load.
    pub default: Option<Default_>,
    pub entity_schema: String,
    pub policies: Vec<String>,
}

pub struct Bundle {
    pub id: String,
    pub version: String,
    pub default: Default_,
    pub digest: String,
    pub policies: PolicySet,
    pub schema: Schema,
}

impl Bundle {
    /// Loads a bundle directory: `bundle.json`, the entity schema it names, and the
    /// policy files it lists. Every file is hashed, so the digest covers what was
    /// actually read rather than what the manifest claims.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let manifest_path = dir.join("bundle.json");
        let manifest_text = std::fs::read_to_string(&manifest_path)
            .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
        let manifest: Manifest = serde_json::from_str(&manifest_text)
            .map_err(|e| format!("{}: {e}", manifest_path.display()))?;
        if manifest.schema != SCHEMA {
            return Err(format!(
                "{}: bundle schema is {}, expected {SCHEMA}",
                manifest_path.display(),
                manifest.schema
            ));
        }
        let default = manifest.default.ok_or_else(|| {
            format!(
                "{}: the bundle states no default, and there is none.\n\
                 deny: an action no rule matched is refused.\n\
                 not_evaluated: an action no rule matched is recorded as undecided.",
                manifest_path.display()
            )
        })?;

        let mut files: Vec<(String, String)> = Vec::new();
        let schema_text = read(dir, &manifest.entity_schema, &mut files)?;
        let (schema, warnings) = Schema::from_cedarschema_str(&schema_text)
            .map_err(|e| format!("{}: {e}", manifest.entity_schema))?;
        for warning in warnings {
            eprintln!("provaneo-recorder: {}: {warning}", manifest.entity_schema);
        }

        let mut policy_text = String::new();
        for name in &manifest.policies {
            let text = read(dir, name, &mut files)?;
            policy_text.push_str(&text);
            policy_text.push('\n');
        }
        let parsed =
            PolicySet::from_str(&policy_text).map_err(|e| format!("policies do not parse: {e}"))?;
        let policies = with_declared_ids(&parsed)?;

        Ok(Self {
            id: manifest.bundle_id,
            version: manifest.version,
            default,
            digest: digest_of(&manifest_text, &files),
            policies,
            schema,
        })
    }

    /// Checks the rules against the entity schema the bundle itself supplies. A rule
    /// that cannot apply to anything is a rule somebody believes is protecting them.
    pub fn validate(&self) -> Vec<String> {
        let validator = cedar_policy::Validator::new(self.schema.clone());
        let result = validator.validate(&self.policies, cedar_policy::ValidationMode::default());
        result
            .validation_errors()
            .map(|e| e.to_string())
            .chain(result.validation_warnings().map(|w| w.to_string()))
            .collect()
    }

    pub fn policy_count(&self) -> usize {
        self.policies.policies().count()
    }
}

fn read(dir: &Path, name: &str, files: &mut Vec<(String, String)>) -> Result<String, String> {
    if name.contains("..") {
        return Err(format!("{name}: a bundle names files inside itself"));
    }
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    files.push((name.to_string(), hash(text.as_bytes())));
    Ok(text)
}

/// The digest of the manifest together with the digest of every file it named, taken
/// over the canonical form so that two machines reading the same bundle agree.
fn digest_of(manifest_text: &str, files: &[(String, String)]) -> String {
    let listing: Value = json!({
        "manifest": hash(manifest_text.as_bytes()),
        "files": files
            .iter()
            .map(|(name, digest)| (name.clone(), json!(digest)))
            .collect::<serde_json::Map<String, Value>>(),
    });
    hash(&receipt_core::jcs::canonicalize(&listing))
}

fn hash(bytes: &[u8]) -> String {
    receipt_core::digest::prefixed(&receipt_core::digest::sha256(bytes))
}

/// Gives each rule the identifier its author wrote in an `@id` annotation.
///
/// Cedar numbers rules `policy0`, `policy1` and so on when it parses a file. Those
/// numbers end up in a receipt as the rules that produced a decision, and `policy1`
/// tells an auditor nothing while `tools.user-deletion.never-from-an-agent` tells them
/// what the customer meant. A rule with no `@id` keeps Cedar's number, and two rules
/// claiming the same identifier is an error rather than a silent overwrite.
fn with_declared_ids(parsed: &PolicySet) -> Result<PolicySet, String> {
    use std::collections::HashSet;
    let mut seen: HashSet<String> = HashSet::new();
    let mut policies = Vec::new();
    for policy in parsed.policies() {
        let declared = policy.annotation("id").map(str::to_string);
        let policy = match declared {
            Some(id) => {
                if !seen.insert(id.clone()) {
                    return Err(format!("two policies both claim the identifier {id}"));
                }
                let id = PolicyId::from_str(&id)
                    .map_err(|e| format!("{id} is not usable as a policy identifier: {e}"))?;
                policy.new_id(id)
            }
            None => {
                seen.insert(policy.id().to_string());
                policy.clone()
            }
        };
        policies.push(policy);
    }
    PolicySet::from_policies(policies).map_err(|e| format!("policies do not load: {e}"))
}
