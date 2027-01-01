//! The app JWT, minted here from the private key the runner holds.
//!
//! GitHub will not let a JWT act on an installation; it lets an app act on its own
//! installations. Suspension is an app-level act, so the only credential that can perform it
//! is one derived from the app's private key, and the key stays in the customer's
//! environment. That is the whole reason the control plane holds no estate credential: there
//! is nothing it could hold that would be of any use here.
//!
//! The JWT is minted fresh for every request and dropped straight after. It is never put in a
//! step result, never logged and never written to a fixture, which is why the redacted form of
//! a request is the only form anything outside this module ever sees.

use base64::Engine as _;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use sha2::Sha256;

/// Why a JWT could not be minted.
///
/// Kept apart from the nine step reasons because the mapping is not one to one: a key that
/// will not parse is a configuration fault the operator must fix, and a signing failure is
/// not, and a receipt that called both the same would send the operator to the wrong place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwtError {
    /// Neither PKCS#1 nor PKCS#8 could read the PEM.
    UnreadableKey,
    /// The key parsed and the signature still did not come out.
    SigningFailed,
    /// The clock handed in was not a timestamp this connector can read.
    UnreadableClock,
}

impl std::fmt::Display for JwtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // The wording names both accepted forms, because the usual cause is a key manager
            // that handed back a certificate or a public key and the operator cannot tell from
            // the file.
            JwtError::UnreadableKey => write!(
                f,
                "the private key is neither a PKCS#1 nor a PKCS#8 RSA private key"
            ),
            JwtError::SigningFailed => write!(f, "the private key would not sign"),
            JwtError::UnreadableClock => write!(f, "the clock is not an RFC 3339 instant"),
        }
    }
}

/// How far back `iat` is set. GitHub's own guidance, to tolerate a runner whose clock is a
/// little ahead of theirs: a JWT issued in GitHub's future is rejected outright.
const IAT_BACKDATE_SECONDS: i64 = 60;

/// How far ahead `exp` is set. GitHub refuses anything more than ten minutes ahead, so nine
/// leaves a minute of headroom for the same drift `iat` is guarding against.
const EXP_AHEAD_SECONDS: i64 = 9 * 60;

/// Mint one app JWT.
///
/// `issuer` is the app's client id where the customer has it, and the numeric app id
/// otherwise. GitHub accepts either and recommends the client id, and both appear in the
/// settings template because an app created before client ids were shown has only the number.
pub fn app_jwt(pem: &str, issuer: &str, now_epoch_seconds: i64) -> Result<String, JwtError> {
    let key = read_pem(pem)?;
    let header = br#"{"alg":"RS256","typ":"JWT"}"#;
    let claims = format!(
        r#"{{"iat":{},"exp":{},"iss":"{}"}}"#,
        now_epoch_seconds - IAT_BACKDATE_SECONDS,
        now_epoch_seconds + EXP_AHEAD_SECONDS,
        // An issuer is a setting, not free text from a plan, and GitHub ids are digits or
        // `Iv` followed by alphanumerics. Escaping it anyway costs nothing and means a
        // mistyped setting cannot produce a document that is not JSON.
        issuer.replace('\\', "\\\\").replace('"', "\\\"")
    );

    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let signing_input = format!("{}.{}", engine.encode(header), engine.encode(claims));
    let signing_key = SigningKey::<Sha256>::new(key);
    let signature = signing_key
        .try_sign(signing_input.as_bytes())
        .map_err(|_| JwtError::SigningFailed)?;
    Ok(format!(
        "{signing_input}.{}",
        engine.encode(signature.to_bytes())
    ))
}

/// Accepts both PEM labels, because GitHub hands out `BEGIN RSA PRIVATE KEY` and a key
/// manager that round-trips the key hands back `BEGIN PRIVATE KEY`. Refusing the second
/// would make the connector look broken to a customer who did nothing wrong.
fn read_pem(pem: &str) -> Result<RsaPrivateKey, JwtError> {
    RsaPrivateKey::from_pkcs1_pem(pem)
        .or_else(|_| RsaPrivateKey::from_pkcs8_pem(pem))
        .map_err(|_| JwtError::UnreadableKey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::EncodePrivateKey;

    /// 1024 bits is below what GitHub issues and is used here only because these tests
    /// generate a key on every run and the arithmetic is the slow part. Nothing in the
    /// connector chooses a key size: it reads whatever the customer was given.
    fn a_key() -> RsaPrivateKey {
        RsaPrivateKey::new(&mut rand::thread_rng(), 1024).expect("a key")
    }

    fn claims_of(token: &str) -> serde_json::Value {
        let part = token.split('.').nth(1).expect("three parts");
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(part)
            .expect("base64url");
        serde_json::from_slice(&bytes).expect("json claims")
    }

    #[test]
    fn reads_both_pem_labels() {
        let key = a_key();
        let pkcs1 = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("pkcs1");
        let pkcs8 = key.to_pkcs8_pem(rsa::pkcs8::LineEnding::LF).expect("pkcs8");
        assert!(pkcs1.contains("BEGIN RSA PRIVATE KEY"));
        assert!(pkcs8.contains("BEGIN PRIVATE KEY"));
        assert!(app_jwt(&pkcs1, "Iv1.abc", 1_798_179_064).is_ok());
        assert!(app_jwt(&pkcs8, "Iv1.abc", 1_798_179_064).is_ok());
    }

    #[test]
    fn claims_are_the_three_github_reads() {
        let pem = a_key()
            .to_pkcs1_pem(rsa::pkcs1::LineEnding::LF)
            .expect("pkcs1");
        let now = 1_798_179_064;
        let token = app_jwt(&pem, "Iv1.abc", now).expect("a token");
        assert_eq!(token.split('.').count(), 3);

        let header = token.split('.').next().unwrap();
        let header: serde_json::Value = serde_json::from_slice(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(header)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(header["alg"], "RS256");
        assert_eq!(header["typ"], "JWT");

        let claims = claims_of(&token);
        assert_eq!(claims["iss"], "Iv1.abc");
        assert_eq!(claims["iat"], now - 60);
        assert_eq!(claims["exp"], now + 540);
        // The one limit GitHub enforces rather than recommends.
        assert!(claims["exp"].as_i64().unwrap() - now <= 600);
    }

    #[test]
    fn refuses_a_pem_that_is_not_a_private_key() {
        assert_eq!(
            app_jwt(
                "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
                "1",
                0
            ),
            Err(JwtError::UnreadableKey)
        );
        assert_eq!(app_jwt("", "1", 0), Err(JwtError::UnreadableKey));
    }

    #[test]
    fn the_signature_verifies_under_the_matching_public_key() {
        use rsa::pkcs1v15::VerifyingKey;
        use rsa::signature::Verifier;

        let key = a_key();
        let pem = key.to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).expect("pkcs1");
        let token = app_jwt(&pem, "1", 1_798_179_064).expect("a token");
        let (signing_input, signature) = token.rsplit_once('.').expect("three parts");
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(signature)
            .expect("base64url");

        let verifying = VerifyingKey::<Sha256>::new(key.to_public_key());
        verifying
            .verify(
                signing_input.as_bytes(),
                &rsa::pkcs1v15::Signature::try_from(signature.as_slice()).expect("a signature"),
            )
            .expect("the signature verifies");
    }
}
