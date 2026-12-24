//! The called agent's own card, and the digest of it.
//!
//! A2A publishes an agent's identity and skills as an Agent Card at
//! `/.well-known/agent-card.json` (specification 8.2 and 14.3). The gateway reads it so
//! that the agent being called is an observed fact rather than something an operator
//! typed, and keeps the digest of the card as it stood when the call was made. A card
//! that quietly changes its skills under the same name is visible in that digest and
//! nowhere else.
//!
//! The card is fetched again on an interval, because a digest taken once at startup
//! would only ever show a change that happened while the gateway was down.

use crate::{empty, Client};
use hyper::Uri;
use recorder_core::record::hash_of;
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub name: Option<String>,
    pub version: Option<String>,
    pub digest: String,
}

impl Card {
    /// The card in the shape the adapter reads: name, version and the digest of the
    /// document the gateway actually fetched.
    pub fn as_callee(&self) -> Value {
        let mut callee = serde_json::Map::new();
        if let Some(name) = &self.name {
            callee.insert("name".into(), json!(name));
        }
        if let Some(version) = &self.version {
            callee.insert("version".into(), json!(version));
        }
        callee.insert("card_digest".into(), json!(self.digest));
        Value::Object(callee)
    }
}

/// Where the card lives for an upstream address: the origin, whatever path the A2A
/// endpoint itself is mounted at.
pub fn card_uri(upstream: &Uri) -> Result<Uri, String> {
    let scheme = upstream.scheme_str().unwrap_or("http");
    let authority = upstream
        .authority()
        .ok_or("the upstream address has no host")?;
    format!("{scheme}://{authority}/.well-known/agent-card.json")
        .parse()
        .map_err(|e| format!("{e}"))
}

/// Why there is no card. The difference matters: a gateway is often started before the
/// agent it stands in front of, so nothing answering yet is worth asking about again
/// soon. An address that answers and has no card is a settled fact, and a usual one when
/// the gateway stands in front of a tool server rather than an agent.
#[derive(Debug, Clone)]
pub enum Missing {
    /// The address answered, and what came back was not a card.
    Answered(String),
    /// Nothing answered at all.
    Unreachable(String),
}

pub async fn fetch(client: &Client, uri: Uri) -> Result<Card, Missing> {
    let request = hyper::Request::builder()
        .method(hyper::Method::GET)
        .uri(uri.clone())
        .header(hyper::header::ACCEPT, "application/json")
        .body(empty())
        .map_err(|e| Missing::Unreachable(e.to_string()))?;
    let response = client
        .request(request)
        .await
        .map_err(|e| Missing::Unreachable(format!("{uri}: {e}")))?;
    let status = response.status();
    if !status.is_success() {
        return Err(Missing::Answered(format!("{uri} answered {status}")));
    }
    let body = http_body_util::BodyExt::collect(response.into_body())
        .await
        .map_err(|e| Missing::Unreachable(format!("{uri}: {e}")))?
        .to_bytes();
    let card: Value = serde_json::from_slice(&body).map_err(|e| {
        Missing::Answered(format!("{uri} answered something that is not a card: {e}"))
    })?;
    Ok(Card {
        name: card.get("name").and_then(Value::as_str).map(str::to_string),
        version: card
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string),
        // The digest is of the card as published, so two readers of the same card agree.
        digest: hash_of(&card),
    })
}

/// The card as the gateway currently knows it. Absent until the first fetch answers, and
/// absent for good if it never does: an agent whose card cannot be read is recorded as
/// an agent whose card could not be read.
pub type Shared = Arc<RwLock<Option<Card>>>;

pub fn shared() -> Shared {
    Arc::new(RwLock::new(None))
}

/// How long to wait before asking again for a card that has never been read. A gateway
/// is often started before the agent it stands in front of, so a single failed fetch at
/// startup must not mean the agent is never named in a receipt.
const FIRST_ATTEMPTS_EVERY: u64 = 2;

/// Fetch now, then every interval. Each answer is compared with the one before, and a
/// change is printed: the operator finds out when an agent they call has been altered.
pub async fn keep_fresh(
    client: Client,
    uri: Uri,
    shared: Shared,
    interval_secs: u64,
    note: impl Fn(String) + Send + Sync + 'static,
) {
    // Said once. A gateway waiting for an agent to come up should not fill the log with
    // the same line every two seconds.
    let mut told: Option<()> = None;
    let mut answered = false;
    loop {
        match fetch(&client, uri.clone()).await {
            Ok(card) => {
                let previous = shared.read().expect("card lock").clone();
                match &previous {
                    Some(old) if old.digest != card.digest => note(format!(
                        "the agent card at {uri} has changed since the gateway started: \
                         {} is now {}. Receipts written from here on carry the new digest.",
                        old.digest, card.digest
                    )),
                    None => note(format!(
                        "calling {}{}, card {}",
                        card.name
                            .as_deref()
                            .unwrap_or("an agent with no name in its card"),
                        card.version
                            .as_deref()
                            .map(|v| format!(" {v}"))
                            .unwrap_or_default(),
                        card.digest
                    )),
                    _ => {}
                }
                *shared.write().expect("card lock") = Some(card);
            }
            Err(missing) => {
                answered = matches!(missing, Missing::Answered(_));
                if shared.read().expect("card lock").is_none() && told.is_none() {
                    told = Some(());
                    note(match &missing {
                        Missing::Answered(reason) => format!(
                            "there is no agent card to read ({reason}). If this gateway \
                             stands in front of a tool server rather than an agent, that is \
                             expected and nothing is missing from its receipts. If it stands \
                             in front of an agent, that agent is not publishing a card, so \
                             its receipts will not name it."
                        ),
                        Missing::Unreachable(reason) => format!(
                            "the called agent's card has not been read yet ({reason}). Until \
                             it is, receipts will not name the agent being called, because \
                             nothing has observed its name. Traffic is forwarded as normal."
                        ),
                    });
                }
            }
        }
        let have_card = shared.read().expect("card lock").is_some();
        if interval_secs == 0 && (have_card || answered) {
            return;
        }
        // Asking again soon is only worth it while nothing has answered. An address that
        // answers and has no card will not grow one in two seconds.
        let wait = if have_card || answered {
            interval_secs.max(FIRST_ATTEMPTS_EVERY)
        } else {
            FIRST_ATTEMPTS_EVERY
        };
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_is_looked_for_at_the_origin_whatever_the_endpoint_path_is() {
        let uri: Uri = "https://agent.example.com/a2a/rpc".parse().unwrap();
        assert_eq!(
            card_uri(&uri).unwrap().to_string(),
            "https://agent.example.com/.well-known/agent-card.json"
        );
    }

    #[test]
    fn a_card_becomes_the_callee_the_adapter_reads() {
        let card = Card {
            name: Some("invoice-agent".into()),
            version: Some("0.9.3".into()),
            digest: "sha256:abc".into(),
        };
        assert_eq!(
            card.as_callee(),
            json!({ "name": "invoice-agent", "version": "0.9.3", "card_digest": "sha256:abc" })
        );
    }
}
