//! Signing. One algorithm, one encoding: ECDSA on P-256 over SHA-256 of the canonical
//! bytes, and the value is base64 of the raw sixty-four byte r||s pair. DER is not a
//! second option, because two encodings of one signature are two digests of one receipt.

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use serde_json::{json, Value};
use std::path::Path;

pub struct Key {
    key: SigningKey,
    key_id: String,
}

/// Says so when a file holding a secret can be read by anyone but its owner. A warning
/// and not a refusal: the operator may have given another account deliberate access, and
/// a recorder that will not start is a recorder that records nothing. On Windows this
/// says nothing, because the permissions there are not a mode and guessing at them would
/// be worse than silence.
pub fn readable_by_others(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).ok()?.permissions().mode() & 0o077;
        if mode != 0 {
            return Some(format!(
                "provaneo-recorder: {} holds a secret and is readable by other accounts on \
                 this machine (mode {:o}). `chmod 600 {}` unless that is deliberate.",
                path.display(),
                mode | 0o600,
                path.display()
            ));
        }
    }
    let _ = path;
    None
}

/// Creates or rewrites a file holding a secret, readable by its owner alone where the
/// system has such a thing.
pub fn write_secret(path: &Path, contents: &str) -> Result<(), String> {
    std::fs::write(path, contents).map_err(|e| format!("{}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

impl Key {
    /// The private key file holds base64 of the thirty-two byte scalar, which is the
    /// shape `provaneo keygen` writes.
    pub fn load(path: &Path, key_id: &str) -> Result<Self, String> {
        if let Some(warning) = readable_by_others(path) {
            eprintln!("{warning}");
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let bytes = B64
            .decode(text.trim())
            .map_err(|e| format!("{}: not base64: {e}", path.display()))?;
        let key = SigningKey::from_slice(&bytes)
            .map_err(|e| format!("{}: not a P-256 private key: {e}", path.display()))?;
        Ok(Self {
            key,
            key_id: key_id.to_string(),
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    /// The detached `signature` member for these canonical bytes.
    pub fn signature(&self, canonical: &[u8]) -> Value {
        let sig: Signature = self.key.sign(canonical);
        json!({
            "alg": receipt_core::keys::ALG,
            "canonicalization": receipt_core::keys::CANONICALIZATION,
            "key_id": self.key_id,
            "value": B64.encode(sig.to_bytes()),
        })
    }

    /// The public half, as the JWK a trust root carries.
    pub fn public_jwk(&self) -> Value {
        let point = self.key.verifying_key().as_affine().to_encoded_point(false);
        let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        json!({
            "kty": "EC",
            "crv": "P-256",
            "x": url.encode(point.x().expect("P-256 point has an x")),
            "y": url.encode(point.y().expect("P-256 point has a y")),
        })
    }
}

/// Makes a key pair for development and for a customer's own first tenant key.
pub fn keygen() -> Result<(String, Value), String> {
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
    let key = SigningKey::from_slice(&seed).map_err(|e| format!("key rejected: {e}"))?;
    let point = key.verifying_key().as_affine().to_encoded_point(false);
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    Ok((
        B64.encode(key.to_bytes()),
        json!({
            "kty": "EC",
            "crv": "P-256",
            "x": url.encode(point.x().expect("P-256 point has an x")),
            "y": url.encode(point.y().expect("P-256 point has a y")),
        }),
    ))
}
