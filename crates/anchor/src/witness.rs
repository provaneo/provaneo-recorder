//! Talking to the witness.
//!
//! The request body is built in `Batch::request` and is five values: the log name, a
//! root, a tree size and two sequence numbers. There is no code here that reads a
//! receipt, so there is no path by which a receipt could be sent, which is a stronger
//! statement than a promise not to send one.

use receipt_core::anchor::Checkpoint;
use serde_json::Value;
use std::time::Duration;

pub enum Outcome {
    /// The witness holds this root for this range and has signed it.
    Witnessed {
        checkpoint: Box<Checkpoint>,
        /// True when the witness already held exactly this checkpoint, which is what an
        /// interrupted earlier attempt looks like.
        repeat: bool,
    },
    /// The witness already holds a different history for this range. This is the answer
    /// the whole arrangement exists to produce.
    Conflict {
        message: String,
        held: Option<Box<Checkpoint>>,
        body: Value,
    },
    /// Wrong token, wrong shape, or a log claimed by somebody else. Retrying will not fix
    /// any of them.
    Refused(String),
    /// Not now. The batch stays where it is and nothing has been recorded as anchored.
    Retry(String),
}

pub trait Submit {
    fn submit(&self, endpoint: &str, token: Option<&str>, request: &Value) -> Outcome;
}

pub struct Http {
    pub timeout_ms: u64,
}

impl Submit for Http {
    fn submit(&self, endpoint: &str, token: Option<&str>, request: &Value) -> Outcome {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_millis(self.timeout_ms)))
            // A refusal is an answer, not an outage. Without this a 409, which is the
            // most important answer this service gives, would arrive as a transport
            // error and be retried for ever instead of being shown to a person.
            .http_status_as_error(false)
            .build();
        let agent: ureq::Agent = config.into();
        let url = format!("{}/v1/checkpoints", endpoint.trim_end_matches('/'));
        let mut call = agent.post(&url).header("content-type", "application/json");
        if let Some(token) = token {
            call = call.header("authorization", &format!("Bearer {token}"));
        }
        let body = serde_json::to_string(request).expect("a request serialises");
        match call.send(&body) {
            Ok(mut response) => {
                let status = response.status().as_u16();
                let text = response.body_mut().read_to_string().unwrap_or_default();
                read(status, &text)
            }
            Err(e) => Outcome::Retry(format!("{e}")),
        }
    }
}

pub fn read(status: u16, text: &str) -> Outcome {
    let body: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return Outcome::Retry(format!(
                "the witness answered {status} with something that is not JSON: {e}"
            ))
        }
    };
    let message = body
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("no reason given")
        .to_string();
    match status {
        200 | 201 => match body.get("checkpoint") {
            Some(c) => match serde_json::from_value::<Checkpoint>(c.clone()) {
                Ok(checkpoint) => Outcome::Witnessed {
                    checkpoint: Box::new(checkpoint),
                    repeat: body.get("repeat").and_then(Value::as_bool).unwrap_or(false),
                },
                Err(e) => Outcome::Refused(format!(
                    "the witness returned an unreadable \
                                                    checkpoint: {e}"
                )),
            },
            None => Outcome::Refused("the witness answered without a checkpoint".into()),
        },
        409 => Outcome::Conflict {
            message,
            held: body
                .get("held")
                .and_then(|h| serde_json::from_value::<Checkpoint>(h.clone()).ok())
                .map(Box::new),
            body,
        },
        400 | 401 | 403 | 413 => Outcome::Refused(message),
        // 429 and anything in the five hundreds are worth trying again. So is a 404,
        // which on a fresh deployment usually means the route is not there yet.
        _ => Outcome::Retry(format!("the witness answered {status}: {message}")),
    }
}

/// Reads and trims the token, per attempt, so that a rotated file is picked up without a
/// restart and a short-lived token is the ordinary case.
pub fn token(path: Option<&std::path::Path>) -> Result<Option<String>, String> {
    match path {
        None => Ok(None),
        Some(path) => {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                return Err(format!("{} is empty", path.display()));
            }
            Ok(Some(trimmed))
        }
    }
}
