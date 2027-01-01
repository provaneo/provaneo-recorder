//! AWS Signature Version 4.
//!
//! This is the part of the AWS estate client that turns a request into a signed one. It
//! lives in the crate rather than in the connector because the connector must never hold
//! a credential: the connector builds a path and a body, the client adds the host and the
//! key and calls this.
//!
//! The algorithm is `AWS4-HMAC-SHA256` over a canonical request, as published. The test
//! at the bottom pins a signature for AWS's own example credential and date, worked out
//! by a second implementation of the published steps rather than by this one. That check
//! matters more than it looks: a wrong signature is refused with the same message as a
//! wrong credential, and no local mock verifies a signature at all, so a signer proved
//! only against a mock has not been proved.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

/// One header of the request, already lowercased by the caller.
pub struct SignedRequest {
    pub authorization: String,
    pub amz_date: String,
    pub content_sha256: String,
    pub session_token: Option<String>,
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hmac(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("hmac takes a key of any length");
    mac.update(message);
    mac.finalize().into_bytes().to_vec()
}

/// Percent-encodes for a canonical request. AWS encodes everything but the unreserved
/// characters, and encodes a slash in a query value but not in a path.
pub fn encode(value: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'~')
            || (keep_slash && *byte == b'/');
        if keep {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Signs one request.
///
/// `amz_date` is the `YYYYMMDDTHHMMSSZ` the caller will also send as `x-amz-date`, and
/// the caller supplies it rather than this function reading a clock, so that a signature
/// is reproducible and testable.
#[allow(clippy::too_many_arguments)]
pub fn sign(
    credentials: &Credentials,
    method: &str,
    host: &str,
    path: &str,
    query: &[(String, String)],
    body: &[u8],
    region: &str,
    service: &str,
    amz_date: &str,
) -> SignedRequest {
    let date = &amz_date[..8];
    let content_sha256 = sha256_hex(body);

    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (encode(k, false), encode(v, false)))
        .collect();
    pairs.sort();
    let canonical_query = pairs
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    // The smallest set that AWS requires, in the order they sort in. A session token is
    // signed when there is one, because a signature that leaves it out is rejected.
    let mut headers: Vec<(String, String)> = vec![
        ("host".into(), host.to_string()),
        ("x-amz-content-sha256".into(), content_sha256.clone()),
        ("x-amz-date".into(), amz_date.to_string()),
    ];
    if let Some(token) = &credentials.session_token {
        headers.push(("x-amz-security-token".into(), token.clone()));
    }
    headers.sort();
    let canonical_headers = headers
        .iter()
        .map(|(name, value)| format!("{name}:{}\n", value.trim()))
        .collect::<String>();
    let signed_headers = headers
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(";");

    let canonical_path = if path.is_empty() { "/" } else { path };
    let canonical_request = format!(
        "{method}\n{canonical_path}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{content_sha256}"
    );

    let scope = format!("{date}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let key = hmac(
        format!("AWS4{}", credentials.secret_access_key).as_bytes(),
        date.as_bytes(),
    );
    let key = hmac(&key, region.as_bytes());
    let key = hmac(&key, service.as_bytes());
    let key = hmac(&key, b"aws4_request");
    let signature = hex(&hmac(&key, string_to_sign.as_bytes()));

    SignedRequest {
        authorization: format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            credentials.access_key_id
        ),
        amz_date: amz_date.to_string(),
        content_sha256,
        session_token: credentials.session_token.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AWS's example credential, date, region and service, with the header set this
    /// signer actually sends. The expected signature was worked out separately from the
    /// published steps, so a mistake in the canonical request, the scope, the signing key
    /// or the ordering changes it.
    ///
    /// It is not AWS's published signature, because the published example signs
    /// `host;x-amz-date` alone and this signer also signs the payload hash, which IAM
    /// wants. The value below is the same algorithm over this signer's header set.
    #[test]
    fn signs_the_worked_example_to_a_pinned_value() {
        let credentials = Credentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            session_token: None,
        };
        let signed = sign(
            &credentials,
            "GET",
            "example.amazonaws.com",
            "/",
            &[("Param1".to_string(), "value1".to_string())],
            b"",
            "us-east-1",
            "service",
            "20150830T123600Z",
        );
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20150830/us-east-1/service/aws4_request, \
             SignedHeaders=host;x-amz-content-sha256;x-amz-date, \
             Signature=2287c0f96af21b7ccf3ee4a2905bcbb2d6f9a94c68d0849f3d1715ef003f2a05"
        );
        // The empty payload hash is a fixed value in every AWS signature.
        assert_eq!(
            signed.content_sha256,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn signs_the_session_token_when_there_is_one() {
        let credentials = Credentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".into(),
            session_token: Some("a-session-token".into()),
        };
        let signed = sign(
            &credentials,
            "POST",
            "iam.amazonaws.com",
            "/",
            &[],
            b"Action=GetRole",
            "us-east-1",
            "iam",
            "20261225T061104Z",
        );
        assert!(
            signed.authorization.contains(
                "SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token"
            ),
            "{}",
            signed.authorization
        );
        assert_eq!(signed.session_token.as_deref(), Some("a-session-token"));
    }

    #[test]
    fn two_runs_of_the_same_request_sign_the_same() {
        let credentials = Credentials {
            access_key_id: "AKIDEXAMPLE".into(),
            secret_access_key: "secret".into(),
            session_token: None,
        };
        let one = sign(
            &credentials,
            "POST",
            "iam.amazonaws.com",
            "/",
            &[],
            b"x",
            "us-east-1",
            "iam",
            "20261225T061104Z",
        );
        let two = sign(
            &credentials,
            "POST",
            "iam.amazonaws.com",
            "/",
            &[],
            b"x",
            "us-east-1",
            "iam",
            "20261225T061104Z",
        );
        assert_eq!(one.authorization, two.authorization);
    }

    #[test]
    fn encodes_the_way_a_canonical_request_needs() {
        assert_eq!(encode("a/b", false), "a%2Fb");
        assert_eq!(encode("a/b", true), "a/b");
        assert_eq!(encode("a b+c", false), "a%20b%2Bc");
        assert_eq!(encode("-_.~", false), "-_.~");
    }
}
