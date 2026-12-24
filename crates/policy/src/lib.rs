//! Policy evaluation, in process, over the customer's own rules.
//!
//! The engine is ours, the rules are theirs, and the receipt records the digest of their
//! bundle together with the version of our engine. That triple is what lets us say, in
//! writing and truthfully, that we evaluated the rules the customer wrote rather than
//! deciding anything ourselves.
//!
//! Three things this crate will never do, and they are design constraints rather than
//! missing features: it never authors, suggests, scores or tunes a policy; it never
//! ships a default bundle; and it never produces an allow that no rule of the
//! customer's asked for.

pub mod bundle;
pub mod signature;

use bundle::{Bundle, Default_};
use cedar_policy::{
    Authorizer, Context, Entities, Entity, EntityUid, Request, RestrictedExpression,
};
use recorder_core::record::{Decision, Observed};
use serde_json::Value;
use std::collections::HashMap;
use std::str::FromStr;
use std::time::Instant;

pub struct Engine {
    bundle: Bundle,
}

impl Engine {
    pub fn new(bundle: Bundle) -> Self {
        Self { bundle }
    }

    pub fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    /// Evaluates one observed action. Deterministic and side-effect free: the same
    /// bundle and the same action give the same decision, forever, which is what makes
    /// a decision reproducible during an investigation.
    pub fn evaluate(&self, observed: &Observed) -> Decision {
        let started = Instant::now();
        let outcome = self.decide(observed);
        let elapsed = started.elapsed().as_micros() as u64;

        let mut decision = match outcome {
            Ok(decision) => decision,
            // An error is never an allow and never a deny. It is the engine saying it
            // could not decide, which is what the configured fail mode then acts on.
            Err(class) => Decision {
                decision: "not_evaluated".into(),
                reason: Some(class),
                matched: Vec::new(),
                obligations: Vec::new(),
                ..self.blank()
            },
        };
        decision.evaluated_in_us = elapsed;
        decision
    }

    fn blank(&self) -> Decision {
        Decision {
            decision: "not_evaluated".into(),
            reason: None,
            bundle_id: self.bundle.id.clone(),
            bundle_digest: self.bundle.digest.clone(),
            bundle_version: self.bundle.version.clone(),
            matched: Vec::new(),
            engine: engine_version(),
            evaluated_in_us: 0,
            obligations: Vec::new(),
        }
    }

    fn decide(&self, observed: &Observed) -> Result<Decision, String> {
        let principal = principal_entity(&observed.principal)?;
        let agent = agent_entity(&observed.agent)?;
        let (estate, resource, tool) = tool_entities(&observed.action)?;
        let action = EntityUid::from_str("Action::\"call\"").map_err(|e| e.to_string())?;

        let context = Context::from_pairs([
            (
                "agent".to_string(),
                RestrictedExpression::new_entity_uid(agent.uid()),
            ),
            (
                "selectors".to_string(),
                RestrictedExpression::new_set(
                    selectors(&observed.action)
                        .into_iter()
                        .map(RestrictedExpression::new_string),
                ),
            ),
        ])
        .map_err(|e| format!("context: {e}"))?;

        let request = Request::new(
            principal.uid(),
            action,
            tool.uid(),
            context,
            Some(&self.bundle.schema),
        )
        .map_err(|e| format!("request does not fit the bundle's schema: {e}"))?;

        let entities = Entities::from_entities(
            [principal, agent, estate, resource, tool],
            Some(&self.bundle.schema),
        )
        .map_err(|e| format!("entities do not fit the bundle's schema: {e}"))?;

        let response = Authorizer::new().is_authorized(&request, &self.bundle.policies, &entities);
        let errors: Vec<String> = response
            .diagnostics()
            .errors()
            .map(|e| e.to_string())
            .collect();
        if !errors.is_empty() {
            return Err(format!("evaluation_error: {}", errors.join("; ")));
        }

        let matched: Vec<String> = response
            .diagnostics()
            .reason()
            .map(|id| id.to_string())
            .collect();

        let mut decision = self.blank();
        decision.matched = matched.clone();

        match response.decision() {
            cedar_policy::Decision::Allow => {
                decision.obligations = self.obligations(&matched);
                decision.decision = if decision.obligations.is_empty() {
                    "allow".into()
                } else {
                    "allow_with_obligations".into()
                };
            }
            cedar_policy::Decision::Deny if matched.is_empty() => {
                // Nothing matched. The bundle's own stated default settles it, and both
                // values are a refusal to pretend a decision was made.
                decision.reason = Some("no_matching_policy".into());
                decision.decision = match self.bundle.default {
                    Default_::Deny => "deny".into(),
                    Default_::NotEvaluated => "not_evaluated".into(),
                };
            }
            cedar_policy::Decision::Deny => decision.decision = "deny".into(),
        }
        Ok(decision)
    }

    /// Obligations are recorded, never performed by us. What the caller does with the
    /// set it is handed is the caller's own behaviour.
    fn obligations(&self, matched: &[String]) -> Vec<String> {
        let mut obligations: Vec<String> = matched
            .iter()
            .filter_map(|id| {
                let id = cedar_policy::PolicyId::from_str(id).ok()?;
                let policy = self.bundle.policies.policy(&id)?;
                policy.annotation("obligation").map(str::to_string)
            })
            .flat_map(|value| {
                value
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .collect();
        obligations.sort();
        obligations.dedup();
        obligations
    }
}

pub fn engine_version() -> String {
    format!("cedar/{}", cedar_policy::get_sdk_version())
}

fn principal_entity(principal: &Value) -> Result<Entity, String> {
    let kind = principal
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("system");
    let id = principal
        .get("subject")
        .and_then(Value::as_str)
        .unwrap_or(kind);
    let mut attrs = HashMap::new();
    attrs.insert(
        "type".to_string(),
        RestrictedExpression::new_string(kind.into()),
    );
    for name in ["idp", "delegation_id"] {
        if let Some(value) = principal.get(name).and_then(Value::as_str) {
            attrs.insert(
                name.to_string(),
                RestrictedExpression::new_string(value.into()),
            );
        }
    }
    entity("Principal", id, attrs)
}

fn agent_entity(agent: &Value) -> Result<Entity, String> {
    let id = agent
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("unidentified");
    let mut attrs = HashMap::new();
    attrs.insert(
        "name".to_string(),
        RestrictedExpression::new_string(
            agent
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(id)
                .to_string(),
        ),
    );
    for name in ["version", "runtime"] {
        if let Some(value) = agent.get(name).and_then(Value::as_str) {
            attrs.insert(
                name.to_string(),
                RestrictedExpression::new_string(value.into()),
            );
        }
    }
    entity("Agent", id, attrs)
}

/// The tool, named `<estate>/<tool>` so that the same tool name in two estates is two
/// different things to a rule, which is what an operator means by it.
/// The three entities a call reaches, innermost last: the estate it lives in, the server
/// or agent it is served by, and the tool itself. They are a hierarchy rather than three
/// strings on one entity, so a rule can say `resource in Estate::"production"` and go on
/// being true for a tool nobody had added when the rule was written.
///
/// Every value here is one a receipt records. Cedar's own word for the thing an action is
/// aimed at is the resource, and in this model that is the tool; the entity called
/// `Resource` is the server the tool is served by, which is what the receipt's resource
/// block names.
fn tool_entities(action: &Value) -> Result<(Entity, Entity, Entity), String> {
    let tool = action
        .get("tool")
        .and_then(Value::as_str)
        .ok_or("the action names no tool")?;
    let resource = action.get("resource");
    let estate = resource
        .and_then(|r| r.get("estate"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let server = resource
        .and_then(|r| r.get("server").or_else(|| r.get("agent")))
        .and_then(Value::as_str);

    let estate_entity = entity(
        "Estate",
        estate,
        HashMap::from([(
            "name".to_string(),
            RestrictedExpression::new_string(estate.into()),
        )]),
    )?;

    // A call whose server the adapter could not read still belongs to its estate, so the
    // middle of the hierarchy is named for what is known rather than left out, which
    // would make `in` behave differently for the same tool on two runs.
    let server_name = server.unwrap_or("unknown");
    let mut resource_attrs = HashMap::from([(
        "name".to_string(),
        RestrictedExpression::new_string(server_name.into()),
    )]);
    if let Some(kind) = resource.and_then(|r| r.get("kind")).and_then(Value::as_str) {
        resource_attrs.insert(
            "kind".to_string(),
            RestrictedExpression::new_string(kind.into()),
        );
    }
    let resource_entity = entity_in(
        "Resource",
        &format!("{estate}/{server_name}"),
        resource_attrs,
        [estate_entity.uid()],
    )?;

    let mut attrs = HashMap::new();
    attrs.insert(
        "estate".to_string(),
        RestrictedExpression::new_string(estate.into()),
    );
    attrs.insert(
        "name".to_string(),
        RestrictedExpression::new_string(tool.into()),
    );
    for (name, value) in [
        ("protocol", action.get("protocol")),
        ("transport", action.get("transport")),
        ("tool_digest", action.get("tool_digest")),
    ] {
        if let Some(value) = value.and_then(Value::as_str) {
            attrs.insert(
                name.to_string(),
                RestrictedExpression::new_string(value.into()),
            );
        }
    }
    if let Some(server) = server {
        attrs.insert(
            "server".to_string(),
            RestrictedExpression::new_string(server.into()),
        );
    }
    let tool_entity = entity_in(
        "Tool",
        &format!("{estate}/{tool}"),
        attrs,
        [resource_entity.uid()],
    )?;

    Ok((estate_entity, resource_entity, tool_entity))
}

fn entity(
    kind: &str,
    id: &str,
    attrs: HashMap<String, RestrictedExpression>,
) -> Result<Entity, String> {
    entity_in(kind, id, attrs, [])
}

fn entity_in(
    kind: &str,
    id: &str,
    attrs: HashMap<String, RestrictedExpression>,
    parents: impl IntoIterator<Item = EntityUid>,
) -> Result<Entity, String> {
    let uid = EntityUid::from_type_name_and_id(
        cedar_policy::EntityTypeName::from_str(kind).map_err(|e| e.to_string())?,
        // Infallible in Cedar: an entity id is any string, so the error type is
        // uninhabited and a `?` here would be dead code that newer compilers reject.
        cedar_policy::EntityId::new(id),
    );
    Entity::new(uid, attrs, parents.into_iter().collect()).map_err(|e| format!("{kind}: {e}"))
}

/// What a rule can match on besides names: the argument names of a tool call, or the
/// kinds of part in a delegation. Both are facts the adapter observed, and neither is
/// a parameter value.
fn selectors(action: &Value) -> Vec<String> {
    let mut selectors: Vec<String> = Vec::new();
    for member in ["argument_names", "part_kinds"] {
        if let Some(values) = action.get(member).and_then(Value::as_array) {
            selectors.extend(values.iter().filter_map(Value::as_str).map(str::to_string));
        }
    }
    selectors.sort();
    selectors.dedup();
    selectors
}
