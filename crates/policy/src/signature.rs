//! The signature over a bundle: who stood behind these rules, and whether the files on
//! disk are still the ones they stood behind.
//!
//! The bundle's digest already says what was read. A digest and a signature answer
//! different questions, though: a digest tells an auditor that two copies of a bundle are
//! the same bundle, and a signature tells the recorder that the copy it has just read is
//! the one its owner published. Without the second, anyone who can write to the bundle
//! directory can change what the rules say and the digest simply follows them.
//!
//! What is signed is a short statement naming the bundle, its version and its digest,
//! canonicalised the same way a receipt is. Signing the digest alone would leave the
//! signature of an old version usable on a renamed bundle.

use crate::bundle::Bundle;
use recorder_core::sign::Key;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "policy-signature/v1";
pub const FILE: &str = "bundle.sig";

/// What the signature covers.
pub fn statement(bundle_id: &str, version: &str, digest: &str) -> Value {
    json!({
        "schema": SCHEMA,
        "bundle_id": bundle_id,
        "version": version,
        "bundle_digest": digest,
    })
}

/// Writes `bundle.sig` beside the bundle. Returns where it went.
pub fn write(dir: &Path, bundle: &Bundle, key: &Key) -> Result<PathBuf, String> {
    let mut signed = statement(&bundle.id, &bundle.version, &bundle.digest);
    let canonical = receipt_core::jcs::canonicalize(&signed);
    signed
        .as_object_mut()
        .expect("a statement is an object")
        .insert("signature".into(), key.signature(&canonical));

    let path = dir.join(FILE);
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&signed).map_err(|e| e.to_string())? + "\n",
    )
    .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Checks `bundle.sig` against the public key the operator configured, and against the
/// bundle that was actually read. Returns the key it was signed with.
pub fn check(dir: &Path, bundle: &Bundle, jwk: &Value) -> Result<String, String> {
    let path = dir.join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|_| {
        format!(
            "{}: there is no signature beside this bundle. `provaneo-recorder policy \
             --bundle <dir> --sign-with <key>` writes one, and policy.public_key says \
             which key it must be signed with.",
            path.display()
        )
    })?;
    let mut signed: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let object = signed
        .as_object_mut()
        .ok_or_else(|| format!("{}: not a signature document", path.display()))?;
    let signature = object
        .remove("signature")
        .ok_or_else(|| format!("{}: the document carries no signature", path.display()))?;

    if object.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
        return Err(format!("{}: schema is not {SCHEMA}", path.display()));
    }
    let value = signature
        .get("value")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{}: the signature has no value", path.display()))?;
    let key_id = signature
        .get("key_id")
        .and_then(Value::as_str)
        .unwrap_or("unnamed")
        .to_string();

    let canonical = receipt_core::jcs::canonicalize(&signed);
    let jwk: receipt_core::keys::Jwk =
        serde_json::from_value(jwk.clone()).map_err(|e| format!("policy.public_key: {e}"))?;
    receipt_core::keys::verify(&canonical, value, &jwk)
        .map_err(|e| format!("{}: the signature does not check out: {e}", path.display()))?;

    // The signature is sound, so now the thing it speaks about has to be the thing that
    // was read. A signature over another version of these rules is not a signature over
    // these rules.
    let said = signed.get("bundle_digest").and_then(Value::as_str);
    if said != Some(bundle.digest.as_str()) {
        return Err(format!(
            "{}: the signature is for bundle digest {}, and the files here are {}. The rules \
             have changed since they were signed.",
            path.display(),
            said.unwrap_or("absent"),
            bundle.digest
        ));
    }
    if signed.get("bundle_id").and_then(Value::as_str) != Some(bundle.id.as_str())
        || signed.get("version").and_then(Value::as_str) != Some(bundle.version.as_str())
    {
        return Err(format!(
            "{}: the signature names a different bundle or version from the one here.",
            path.display()
        ));
    }
    Ok(key_id)
}
