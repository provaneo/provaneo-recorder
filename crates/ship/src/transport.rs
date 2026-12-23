//! How a batch leaves the machine, and the three answers the shipper understands.
//!
//! The trait exists so that the awkward cases, an ingest that is down for a week, one
//! that has already seen the batch, one that refuses it outright, are tested
//! deterministically rather than by unplugging something and hoping.

use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};

pub enum Outcome {
    /// The far side has it. The cursor may move.
    Accepted { accepted: usize, duplicates: usize },
    /// Not now. Wait and send the same batch again.
    Retry(String),
    /// Retrying will not help: the credentials, the shape of the request or the tenant
    /// are wrong. The receipts stay spooled and a person is told.
    Refused(String),
}

pub trait Transport {
    fn send(&self, endpoint: &str, token: Option<&str>, lines: &[String]) -> Outcome;
}

/// The real one. A batch is newline-delimited JSON, which is what the spool already
/// holds, so nothing is reserialised on the way out.
pub struct Http {
    pub timeout_ms: u64,
}

impl Default for Http {
    fn default() -> Self {
        Self { timeout_ms: 10_000 }
    }
}

impl Transport for Http {
    fn send(&self, endpoint: &str, token: Option<&str>, lines: &[String]) -> Outcome {
        let body = format!("{}\n", lines.join("\n"));
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_millis(self.timeout_ms)))
            // Without this, a refusal arrives as a transport error and reads like an
            // outage, so the shipper would retry a 401 for ever instead of stopping.
            .http_status_as_error(false)
            .build();
        let agent: ureq::Agent = config.into();

        let mut request = agent
            .post(endpoint)
            .header("content-type", "application/x-ndjson");
        if let Some(token) = token {
            request = request.header("authorization", &format!("Bearer {token}"));
        }

        match request.send(&body) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let text = response.body_mut().read_to_string().unwrap_or_default();
                if (200..300).contains(&status) {
                    let answer: serde_json::Value =
                        serde_json::from_str(&text).unwrap_or_else(|_| json!({}));
                    let accepted = answer["accepted"].as_u64().unwrap_or(lines.len() as u64);
                    let duplicates = answer["duplicates"].as_u64().unwrap_or(0);
                    Outcome::Accepted {
                        accepted: accepted as usize,
                        duplicates: duplicates as usize,
                    }
                } else if status == 408 || status == 429 || status >= 500 {
                    Outcome::Retry(format!("HTTP {status}"))
                } else {
                    Outcome::Refused(format!("HTTP {status}: {}", text.trim()))
                }
            }
            // A connection that was never made is the offline case, which is the one
            // this component exists to survive.
            Err(e) => Outcome::Retry(e.to_string()),
        }
    }
}

/// A transport that answers from a script. Used by the tests.
pub struct Recording {
    script: Script,
    calls: AtomicU32,
    /// Every line this transport was actually handed, in order, so a test can assert that
    /// what the cursor claims was delivered really was.
    seen: std::sync::Mutex<Vec<String>>,
}

enum Script {
    Accept,
    Duplicate,
    Refuse,
    FailTimes(u32),
}

impl Recording {
    fn with(script: Script) -> Self {
        Self {
            script,
            calls: AtomicU32::new(0),
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }
    pub fn accepting() -> Self {
        Self::with(Script::Accept)
    }
    pub fn duplicating() -> Self {
        Self::with(Script::Duplicate)
    }
    pub fn refusing() -> Self {
        Self::with(Script::Refuse)
    }
    pub fn failing_then_accepting(times: u32) -> Self {
        Self::with(Script::FailTimes(times))
    }
    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("seen lock").clone()
    }
}

impl Transport for Recording {
    fn send(&self, _endpoint: &str, _token: Option<&str>, lines: &[String]) -> Outcome {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen
            .lock()
            .expect("seen lock")
            .extend(lines.iter().cloned());
        match self.script {
            Script::Accept => Outcome::Accepted {
                accepted: lines.len(),
                duplicates: 0,
            },
            Script::Duplicate => Outcome::Accepted {
                accepted: 0,
                duplicates: lines.len(),
            },
            Script::Refuse => Outcome::Refused("HTTP 401: token expired".into()),
            Script::FailTimes(times) if call < times => Outcome::Retry("HTTP 503".into()),
            Script::FailTimes(_) => Outcome::Accepted {
                accepted: lines.len(),
                duplicates: 0,
            },
        }
    }
}
