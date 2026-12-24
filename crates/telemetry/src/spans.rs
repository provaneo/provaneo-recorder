//! One span per recorded action, sent to the collector the customer names.
//!
//! OTLP over HTTP with a JSON body, written by hand. The protocol's JSON encoding is part
//! of the specification and every collector accepts it, and the alternative is the
//! generated protobuf stack inside a binary whose whole argument is that it is one static
//! file. The span says what the receipt says and no more: the tool, the outcome, the
//! decision, the estate, the receipt's own id. No argument, no value, no principal, since
//! a trace usually lands somewhere with a shorter retention and a wider audience than the
//! records themselves.

use serde_json::{json, Value};

/// What one recorded action looked like, in the terms a trace uses.
#[derive(Debug, Clone)]
pub struct Span {
    pub trace_id: String,
    pub span_id: String,
    pub name: String,
    pub started_unix_nanos: u128,
    pub duration_nanos: u128,
    pub tool: String,
    pub protocol: String,
    pub estate: String,
    pub outcome: String,
    pub decision: Option<String>,
    pub receipt_id: String,
    pub sequence: u64,
    /// False only where the outcome itself says the action did not succeed.
    pub ok: bool,
}

fn attribute(key: &str, value: Value) -> Value {
    let typed = match value {
        Value::String(text) => json!({ "stringValue": text }),
        Value::Number(number) if number.is_u64() => {
            json!({ "intValue": number.as_u64().unwrap_or_default().to_string() })
        }
        Value::Bool(flag) => json!({ "boolValue": flag }),
        other => json!({ "stringValue": other.to_string() }),
    };
    json!({ "key": key, "value": typed })
}

/// The OTLP payload for a batch of spans, as `/v1/traces` expects it.
pub fn payload(service_name: &str, service_version: &str, spans: &[Span]) -> Value {
    let encoded: Vec<Value> = spans
        .iter()
        .map(|span| {
            let mut attributes = vec![
                attribute("provaneo.tool", json!(span.tool)),
                attribute("provaneo.protocol", json!(span.protocol)),
                attribute("provaneo.estate", json!(span.estate)),
                attribute("provaneo.outcome", json!(span.outcome)),
                attribute("provaneo.receipt_id", json!(span.receipt_id)),
                attribute("provaneo.sequence", json!(span.sequence)),
            ];
            if let Some(decision) = &span.decision {
                attributes.push(attribute("provaneo.decision", json!(decision)));
            }
            json!({
                "traceId": span.trace_id,
                "spanId": span.span_id,
                "name": span.name,
                // A recorded action is work somebody else's client asked for, which is
                // what SPAN_KIND_SERVER means. 3 is its number in the protocol.
                "kind": 3,
                "startTimeUnixNano": span.started_unix_nanos.to_string(),
                "endTimeUnixNano": (span.started_unix_nanos + span.duration_nanos).to_string(),
                "attributes": attributes,
                // 0 unset, 1 ok, 2 error. An action that failed is not an error in the
                // recorder, so the status follows the action and the message says so.
                "status": match span.ok {
                    true => json!({ "code": 1 }),
                    false => json!({ "code": 2, "message": span.outcome }),
                },
            })
        })
        .collect();

    json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [
                    attribute("service.name", json!(service_name)),
                    attribute("service.version", json!(service_version)),
                ]
            },
            "scopeSpans": [{
                "scope": { "name": "provaneo-recorder" },
                "spans": encoded
            }]
        }]
    })
}

/// Sends one batch. Returns the collector's own words when it refuses, for the log.
///
/// A trace that cannot be delivered is never retried and never queued: the receipts are
/// the record, and a recorder that held traffic open waiting for a monitoring stack would
/// have put the monitoring stack in the path of the customer's agent.
pub fn send(
    endpoint: &str,
    token: Option<&str>,
    timeout_ms: u64,
    body: &Value,
) -> Result<(), String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_millis(timeout_ms)))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();
    let mut request = agent
        .post(endpoint)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", &format!("Bearer {token}"));
    }
    match request.send(&body.to_string()) {
        Ok(response) => {
            let status = response.status().as_u16();
            match (200..300).contains(&status) {
                true => Ok(()),
                false => Err(format!("the collector answered {status}")),
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

/// A background sender, so that nothing on the recording path waits for a collector.
///
/// The channel is bounded and a full channel loses the span rather than blocking. That is
/// the right way round: the receipts are the record and a trace is a convenience, so a
/// collector having a bad afternoon must never slow down, let alone stop, the thing that
/// writes the record. Lost spans are counted and said out loud when the run ends.
pub struct Traces {
    tx: std::sync::mpsc::SyncSender<Span>,
    lost: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

/// How many spans wait to be sent before the next one is dropped, and how many go in one
/// request. A batch of 64 at a thousand calls a minute is one request every four seconds.
const QUEUE: usize = 1024;
const BATCH: usize = 64;

impl Traces {
    pub fn start(
        endpoint: String,
        token_file: Option<std::path::PathBuf>,
        timeout_ms: u64,
        service_name: String,
        service_version: String,
    ) -> (Self, std::thread::JoinHandle<()>) {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Span>(QUEUE);
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let handle = std::thread::spawn(move || {
            let mut batch: Vec<Span> = Vec::with_capacity(BATCH);
            // Block for the first span of a batch, then take whatever else is already
            // waiting. No timer: a quiet recorder sends one span per request and a busy
            // one fills a batch, which is the behaviour a collector expects. The loop ends
            // when the recorder drops its end of the channel.
            while let Ok(first) = rx.recv() {
                batch.push(first);
                while batch.len() < BATCH {
                    match rx.try_recv() {
                        Ok(span) => batch.push(span),
                        Err(_) => break,
                    }
                }
                // Read before every request, so a rotated short-lived token needs no
                // restart. The same reasoning as the shipper's.
                let token = token_file.as_ref().and_then(|path| {
                    std::fs::read_to_string(path)
                        .ok()
                        .map(|text| text.trim().to_string())
                });
                let body = payload(&service_name, &service_version, &batch);
                if let Err(e) = send(&endpoint, token.as_deref(), timeout_ms, &body) {
                    eprintln!(
                        "provaneo-recorder: {} span(s) were not delivered to {endpoint}: {e}. \
                         The receipts are unaffected.",
                        batch.len()
                    );
                }
                batch.clear();
            }
        });
        (Self { tx, lost }, handle)
    }

    /// Never blocks and never fails. A span that cannot be queued is counted and gone.
    pub fn push(&self, span: Span) {
        if self.tx.try_send(span).is_err() {
            self.lost.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    pub fn lost(&self) -> u64 {
        self.lost.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span() -> Span {
        Span {
            trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".into(),
            span_id: "00f067aa0ba902b7".into(),
            name: "write_file".into(),
            started_unix_nanos: 1_766_000_000_000_000_000,
            duration_nanos: 7_000_000,
            tool: "write_file".into(),
            protocol: "mcp/2026-07-28".into(),
            estate: "example-files".into(),
            outcome: "succeeded".into(),
            decision: Some("not_evaluated".into()),
            receipt_id: "01MAM179KQ26C6XR21PMKQ3FHM".into(),
            sequence: 4,
            ok: true,
        }
    }

    #[test]
    fn the_payload_is_the_shape_a_collector_expects() {
        let body = payload("provaneo-recorder", "0.1.6", &[span()]);
        let encoded = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        assert_eq!(
            encoded["traceId"],
            json!("4bf92f3577b34da6a3ce929d0e0e4736")
        );
        assert_eq!(encoded["startTimeUnixNano"], json!("1766000000000000000"));
        assert_eq!(encoded["endTimeUnixNano"], json!("1766000000007000000"));
        assert_eq!(encoded["status"]["code"], json!(1));
        assert_eq!(encoded["kind"], json!(3));
    }

    #[test]
    fn a_span_carries_nothing_about_what_the_call_was_passed() {
        let mut span = span();
        span.tool = "write_file".into();
        let body = payload("provaneo-recorder", "0.1.6", &[span]).to_string();
        for forbidden in ["params", "argument", "arguments", "principal", "subject"] {
            assert!(
                !body.contains(forbidden),
                "a span must not carry {forbidden}: {body}"
            );
        }
    }

    #[test]
    fn a_failed_action_is_reported_as_one_without_becoming_our_error() {
        let mut span = span();
        span.ok = false;
        span.outcome = "jsonrpc_error".into();
        let body = payload("provaneo-recorder", "0.1.6", &[span]);
        let status = &body["resourceSpans"][0]["scopeSpans"][0]["spans"][0]["status"];
        assert_eq!(status["code"], json!(2));
        assert_eq!(status["message"], json!("jsonrpc_error"));
    }
}
