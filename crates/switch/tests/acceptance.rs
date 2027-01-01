//! A plan is acted on only when its signature checks out. Everything else is noise.
//!
//! These tests are here because the hosted service shipped plans with an empty signature
//! on 25 December: it handed base64 text to a signer that expected bytes, and the empty
//! string came back with every status code correct. The executor refused those plans,
//! but nothing in this repository proved that it would, and a check nobody tests is a
//! check nobody can rely on.
//!
//! Each case below fails if the corresponding check is removed from `Plan::accept`.

use p256::ecdsa::{signature::Signer, Signature as P256Signature, SigningKey};
use receipt_core::jcs;
use receipt_core::keys::TrustRoot;
use recorder_switch::plan::{Plan, Refusal, Signature};
use serde_json::{json, Value};

/// Two fixed keys. One is the account's, the other is somebody else's.
const OURS: [u8; 32] = [
    0x4d, 0x2b, 0x1c, 0x9a, 0x7f, 0x30, 0x55, 0xe1, 0x08, 0xba, 0xc3, 0x61, 0x92, 0x4e, 0xd7, 0x15,
    0x86, 0x2a, 0xf0, 0x39, 0x5b, 0xcc, 0x14, 0x77, 0xa8, 0x61, 0x0d, 0xe3, 0x29, 0x94, 0x6b, 0x52,
];
const THEIRS: [u8; 32] = [
    0x11, 0x9c, 0x4a, 0x27, 0x63, 0xd8, 0x05, 0xbe, 0x72, 0x3f, 0x16, 0xa4, 0xcd, 0x58, 0x90, 0x2b,
    0xe7, 0x41, 0x6f, 0x0c, 0x38, 0xd5, 0x92, 0x1a, 0x04, 0xfb, 0x67, 0x2e, 0x85, 0xc3, 0x50, 0x79,
];

const TENANT: &str = "ten_test";
const KEY_ID: &str = "ten_test/epoch/1";
const NOW: &str = "2026-12-25T09:00:00.000Z";

fn b64(bytes: &[u8]) -> String {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    B64.encode(bytes)
}

fn b64url(bytes: &[u8]) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD as URL, Engine as _};
    URL.encode(bytes)
}

/// A trust root holding the account's public key under `KEY_ID`, and nothing else.
fn trust_root() -> TrustRoot {
    let key = SigningKey::from_slice(&OURS).expect("a fixed test key");
    let point = key.verifying_key().to_encoded_point(false);
    let root = json!({
        "schema": "trust-root/v1",
        "issued_at": "2026-01-01T00:00:00.000Z",
        "keys": [{
            "key_id": KEY_ID,
            "tenant_id": TENANT,
            "not_before": "2026-01-01T00:00:00.000Z",
            "not_after": "2027-12-31T23:59:59.000Z",
            "alg": "ecdsa-p256-sha256",
            "public_key": {
                "kty": "EC",
                "crv": "P-256",
                "x": b64url(point.x().expect("x")),
                "y": b64url(point.y().expect("y")),
            },
        }],
    });
    TrustRoot::from_json(&root.to_string()).expect("a trust root")
}

fn body() -> Value {
    json!({
        "schema": "revocation-plan/v1",
        "plan_id": "rvp_01MANXY43DPPB4JPBBEZKGT6RV",
        "tenant_id": TENANT,
        "mode": "revoke",
        "target": { "agent_id": "spiffe://acme.example/ns/prod/agent/refund-bot" },
        "reason": "credential suspected leaked in ticket 884213",
        "operator": { "subject": "00u1a9ztv2QkLmN0h7", "idp": "https://acme.okta.com" },
        "compiled_at": "2026-12-25T08:59:00.000Z",
        "not_after": "2026-12-25T09:14:00.000Z",
        "stage_order": [1, 2, 3, 4, 5],
        "stage_order_source": "default",
        "stages": [{
            "stage": 4,
            "name": "withdraw_application_access",
            "steps": [{
                "step_id": "rvs_01MANXY43DPPB4JPBBEZKGT6RV_4_mcp-gateway",
                "stage": 4,
                "estate": "mcp-gateway",
                "connector": "mcp-gateway/1",
                "action": "disable_registration",
                "params": { "agent_id": "spiffe://acme.example/ns/prod/agent/refund-bot" },
                "idempotency_key": "d0b4f6c1a2e3",
                "observed": true,
                "reach": "Refuses every call this agent makes through this gateway. It does not \
                          reach a token the agent already holds.",
            }],
        }],
    })
}

/// A plan with whatever signature the caller asks for.
fn plan_with(signature: Option<Signature>) -> Plan {
    let mut plan: Plan = serde_json::from_value(body()).expect("a plan");
    plan.signature = signature;
    plan
}

/// Signed over this plan's own canonical bytes, with the key given.
fn signed_by(key_bytes: &[u8; 32], key_id: &str) -> Plan {
    let unsigned = plan_with(None);
    let key = SigningKey::from_slice(key_bytes).expect("a fixed test key");
    let signature: P256Signature = key.sign(&unsigned.canonical());
    plan_with(Some(Signature {
        alg: "ecdsa-p256-sha256".into(),
        canonicalization: "jcs/rfc8785".into(),
        key_id: key_id.into(),
        value: b64(&signature.to_bytes()),
    }))
}

fn refusal(plan: &Plan) -> Refusal {
    plan.accept(&trust_root(), TENANT, NOW)
        .expect_err("this plan should have been refused")
}

#[test]
fn a_properly_signed_plan_is_accepted() {
    signed_by(&OURS, KEY_ID)
        .accept(&trust_root(), TENANT, NOW)
        .expect("a plan signed by the account's own key is run");
}

/// The hosted service's defect, exactly: `btoa("")`, every status code correct.
#[test]
fn a_plan_whose_signature_is_empty_is_refused() {
    let mut plan = signed_by(&OURS, KEY_ID);
    plan.signature.as_mut().expect("signed").value = String::new();
    let refusal = refusal(&plan);
    assert!(
        matches!(refusal, Refusal::BadSignature(_)),
        "an empty signature must be refused as a bad signature, not accepted: {refusal}"
    );
    assert!(
        refusal.to_string().contains("0 bytes"),
        "the refusal should say how long the signature was: {refusal}"
    );
}

#[test]
fn a_plan_carrying_no_signature_at_all_is_refused() {
    assert!(matches!(refusal(&plan_with(None)), Refusal::Unsigned));
}

#[test]
fn a_plan_whose_signature_is_malformed_is_refused() {
    for (what, value) in [
        ("not base64", "this is not base64 at all !!".to_string()),
        ("too short", b64(&[0u8; 32])),
        ("too long", b64(&[0u8; 96])),
        ("the right length and nonsense", b64(&[7u8; 64])),
    ] {
        let mut plan = signed_by(&OURS, KEY_ID);
        plan.signature.as_mut().expect("signed").value = value;
        let refusal = refusal(&plan);
        assert!(
            matches!(refusal, Refusal::BadSignature(_)),
            "{what} must be refused: {refusal}"
        );
    }
}

/// Signed properly, by somebody else, and presented under the account's own key id. The
/// signature is well formed and sixty-four bytes long, so only checking it against the
/// published key catches this.
#[test]
fn a_plan_signed_by_another_key_is_refused() {
    let plan = signed_by(&THEIRS, KEY_ID);
    let refusal = refusal(&plan);
    assert!(
        matches!(refusal, Refusal::BadSignature(_)),
        "a plan signed by a key that is not the account's must be refused: {refusal}"
    );
}

/// The same, under a key id the trust root has never heard of.
#[test]
fn a_plan_signed_under_an_unknown_key_id_is_refused() {
    let plan = signed_by(&THEIRS, "ten_test/epoch/9");
    assert!(matches!(refusal(&plan), Refusal::UnknownKey(_)));
}

/// A signature covers the bytes it was made over and nothing else. Changing the target
/// after signing is the attack the signature exists for.
#[test]
fn a_plan_altered_after_signing_is_refused() {
    let mut plan = signed_by(&OURS, KEY_ID);
    plan.target.agent_id = "spiffe://acme.example/ns/prod/agent/payroll-bot".into();
    assert!(matches!(refusal(&plan), Refusal::BadSignature(_)));
}

#[test]
fn a_plan_for_another_tenant_is_refused_before_its_signature_is_even_read() {
    let mut plan = signed_by(&OURS, KEY_ID);
    plan.tenant_id = "ten_somebody_else".into();
    assert!(matches!(refusal(&plan), Refusal::WrongTenant { .. }));
}

#[test]
fn a_plan_past_its_not_after_is_refused() {
    let plan = signed_by(&OURS, KEY_ID);
    let refusal = plan
        .accept(&trust_root(), TENANT, "2026-12-25T09:15:00.000Z")
        .expect_err("an expired plan should have been refused");
    assert!(matches!(refusal, Refusal::Expired { .. }));
}

/// `observed` has three states and a plan may carry any of them. `null` arrives from a
/// control plane that could not read its ledger, and the executor must accept it rather
/// than refuse the plan: a switch-off is never blocked on ingest state. Added 27 December
/// 2026 with the engine change that stopped an unreadable ledger reading as `false`.
#[test]
fn a_step_may_say_it_is_not_known_whether_the_agent_acted_there() {
    for (written, expected) in [("true", Some(true)), ("false", Some(false)), ("null", None)] {
        let json = format!(
            r#"{{"step_id":"s1","stage":4,"estate":"mcp-gateway","connector":"mcp-gateway/1",
                 "action":"disable_registration","params":{{}},"idempotency_key":"k1",
                 "observed":{written}}}"#
        );
        let step: recorder_switch::plan::Step =
            serde_json::from_str(&json).unwrap_or_else(|e| panic!("observed {written}: {e}"));
        assert_eq!(step.observed, expected, "observed {written}");
    }

    // And a step that names no `observed` at all is read the same way as `null`, never as
    // "this agent was never seen acting here".
    let json = r#"{"step_id":"s1","stage":4,"estate":"mcp-gateway","connector":"mcp-gateway/1",
                   "action":"disable_registration","params":{},"idempotency_key":"k1"}"#;
    let step: recorder_switch::plan::Step = serde_json::from_str(json).expect("parses");
    assert_eq!(step.observed, None);
}

/// Signs a whole document as it stands, the way the control plane does, and hands back the
/// JSON text rather than a struct, so the plan under test is parsed from bytes like a real
/// one.
fn signed_document(mut document: Value) -> String {
    let unsigned = jcs::canonicalize(&document);
    let key = SigningKey::from_slice(&OURS).expect("a fixed test key");
    let signature: P256Signature = key.sign(&unsigned);
    document["signature"] = json!({
        "alg": "ecdsa-p256-sha256",
        "canonicalization": "jcs/rfc8785",
        "key_id": KEY_ID,
        "value": b64(&signature.to_bytes()),
    });
    document.to_string()
}

/// The fault the first hosted run hit on 29 December.
///
/// The control plane signed the plan correctly and this executor refused it, because the
/// bytes it checked were its own rendering of its own struct rather than the document that
/// arrived. Anything the service sends that the struct does not model disappears on the way
/// in, and the signature then cannot check out. A format with a version number has to be
/// able to carry a member this code has not heard of.
#[test]
fn a_member_this_code_does_not_know_about_does_not_break_the_signature() {
    let mut document = body();
    document["settlement_hint"] = json!("added by a later version of the control plane");
    let plan = Plan::from_json(&signed_document(document)).expect("a plan");
    plan.accept(&trust_root(), TENANT, NOW)
        .expect("the control plane signed this document and the executor must accept it");
}

/// The same fault from the other side: a member this code knows about but would not write
/// back, because it is empty.
#[test]
fn an_empty_list_the_service_sent_is_part_of_what_was_signed() {
    let mut document = body();
    document["excluded"] = json!([]);
    let plan = Plan::from_json(&signed_document(document)).expect("a plan");
    plan.accept(&trust_root(), TENANT, NOW)
        .expect("an empty list in the signed bytes is still in the signed bytes");
}

/// And the part that makes the two above worth anything: checking what arrived must not
/// mean accepting whatever arrived.
#[test]
fn a_document_changed_after_it_was_signed_is_still_refused() {
    let text = signed_document(body());
    let tampered = text.replace(
        "credential suspected leaked",
        "credential definitely leaked",
    );
    assert_ne!(text, tampered, "the test changed something");
    let plan = Plan::from_json(&tampered).expect("a plan");
    assert!(
        matches!(refusal(&plan), Refusal::BadSignature(_)),
        "a reason changed after signing is a different plan"
    );
}
