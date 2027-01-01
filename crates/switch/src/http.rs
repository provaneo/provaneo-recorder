//! The halves that hold a credential: one client per estate, and the control plane.
//!
//! Everything in this file runs on the customer's machine. The estate tokens are read
//! from files on each call, so a rotated token needs no restart, and they are never put
//! in a log line, a step result or anything sent to the control plane.

use crate::connector::{EstateClient, EstateRequest, EstateResponse, Unreachable};
use crate::plan::Plan;
use crate::result::{Reporter, StepResult};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The share of the whole budget one connection attempt may spend.
///
/// An address that does not answer costs the entire budget when connecting has no limit of
/// its own, so the attempt that would have worked never happens. The first hosted run met
/// this as scattered timeouts on a machine whose AAAA record does not answer, diagnosed
/// three separate ways before somebody printed the address. A quarter leaves room for the
/// other addresses a host resolves to.
const CONNECT_SHARE: u32 = 4;

fn agent(timeout_ms: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(timeout_ms)))
        .timeout_connect(Some(Duration::from_millis(
            (timeout_ms / CONNECT_SHARE as u64).max(1_000),
        )))
        // A refusal is an answer and has to reach the connector as one. Without this a
        // 403 arrives as a transport error and reads like an outage, which is the
        // difference between "your token lacks a permission" and "we could not reach it".
        .http_status_as_error(false)
        .build()
        .into()
}

/// The host and port a URL names, for saying which addresses were in play.
pub(crate) fn host_and_port(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?']).next()?;
    let default = if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        80
    };
    if let Some(end) = authority.strip_prefix('[') {
        let (host, tail) = end.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(default);
        return Some((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => Some((host.to_string(), port.parse().ok()?)),
        None => Some((authority.to_string(), default)),
    }
}

/// A transport failure, with the addresses this host resolves to named.
///
/// A message saying only `timeout: global` sends the reader to look at the service. On a
/// machine where one of the host's addresses does not answer, the service is fine and the
/// only thing that explains the evening is the list of addresses. This resolves again
/// rather than reporting which address was used, which ureq does not expose, so it says
/// what was in play and no more.
fn transport(url: &str, error: impl std::fmt::Display) -> String {
    let listed = host_and_port(url)
        .and_then(|(host, port)| {
            std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), port)).ok()
        })
        .map(|addrs| addrs.map(|a| a.to_string()).collect::<Vec<_>>().join(", "))
        .filter(|list| !list.is_empty());
    match listed {
        Some(list) => format!(
            "{url}: {error}. That host resolves to {list}; an address that does not answer \
             can use the whole budget while another would have worked."
        ),
        None => format!("{url}: {error}"),
    }
}

/// One request, whichever shape it is. ureq types a request by whether it carries a
/// body, so the two cases are written out once here rather than at every call site.
fn send(
    agent: &ureq::Agent,
    method: &str,
    url: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let bearer = format!("Bearer {token}");
    match body {
        Some(body) => {
            let built = match method {
                "PUT" => agent.put(url),
                "POST" => agent.post(url),
                "PATCH" => agent.patch(url),
                other => return Err(format!("{other} does not carry a body here")),
            };
            built
                .header("authorization", &bearer)
                .header("content-type", "application/json")
                .send(&body.to_string())
        }
        None => {
            let built = match method {
                "GET" => agent.get(url),
                "DELETE" => agent.delete(url),
                other => return Err(format!("{other} is not a method a connector uses")),
            };
            built.header("authorization", &bearer).call()
        }
    }
    .map_err(|e| e.to_string())
}

fn read_token(path: &Path) -> Result<String, String> {
    let token = std::fs::read_to_string(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(format!("{} is empty", path.display()));
    }
    Ok(token)
}

/// One estate, over HTTP.
pub struct HttpEstate {
    address: String,
    token_file: PathBuf,
    timeout_ms: u64,
}

impl HttpEstate {
    pub fn new(address: &str, token_file: &Path, timeout_ms: u64) -> Self {
        Self {
            address: address.trim_end_matches('/').to_string(),
            token_file: token_file.to_path_buf(),
            timeout_ms,
        }
    }
}

impl EstateClient for HttpEstate {
    fn call(&self, request: &EstateRequest) -> Result<EstateResponse, Unreachable> {
        let token = read_token(&self.token_file).map_err(Unreachable::new)?;
        let mut url = format!("{}{}", self.address, request.path);
        if !request.query.is_empty() {
            let pairs: Vec<String> = request
                .query
                .iter()
                .map(|(key, value)| {
                    let text = value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or(value.to_string());
                    format!("{}={}", encode(key), encode(&text))
                })
                .collect();
            url.push('?');
            url.push_str(&pairs.join("&"));
        }

        let mut response = send(
            &agent(self.timeout_ms),
            &request.method,
            &url,
            &token,
            request.body.as_ref(),
        )
        .map_err(|e| Unreachable::new(transport(&url, e)))?;
        let status = response.status().as_u16();
        let retry_after_ms = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok())
            .map(|seconds| seconds * 1_000);
        let text = response.body_mut().read_to_string().unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(EstateResponse {
            status,
            body,
            retry_after_ms,
        })
    }
}

/// A session token and the moment it stops being usable.
struct Session {
    token: String,
    good_until: Instant,
}

/// The control plane, as the executor talks to it: fetch a signed plan, report a step.
///
/// Nothing the executor sends carries a credential or a payload, and nothing it fetches
/// can act on its own: a plan is inert data this executor chooses to carry out.
/// One plan the control plane says is waiting for this executor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub plan_id: String,
    /// The steps still waiting, by their own identifiers. An EMPTY list means this plan
    /// has nothing left for a runner: every step has been reported and it has not settled
    /// yet, which is why it is still listed rather than gone, and gone would read as
    /// settled. `None` means the control plane said nothing about steps, and then the
    /// whole plan is carried out, which is the older behaviour.
    pub steps: Option<Vec<String>>,
    /// The plan's state as the control plane holds it. A runner acts on `executing` and
    /// nothing else, and it reads this rather than assuming, because a plan can be
    /// cancelled between the answer and the fetch.
    pub state: String,
}

pub struct ControlPlane {
    base: String,
    token_file: PathBuf,
    timeout_ms: u64,
    /// The session the executor key bought, and when it stops being one.
    session: std::sync::Mutex<Option<Session>>,
    /// What the control plane said when the run settled. The sentence a person reads at
    /// the end has one owner, and it is the engine: it is the only side that knows how
    /// many systems were read back. The executor repeats what it was told and writes no
    /// version of its own.
    settlement: std::sync::Mutex<Option<String>>,
}

impl ControlPlane {
    pub fn new(base: &str, token_file: &Path, timeout_ms: u64) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            token_file: token_file.to_path_buf(),
            timeout_ms,
            session: std::sync::Mutex::new(None),
            settlement: std::sync::Mutex::new(None),
        }
    }

    /// The executor key buys a session, and the session is what every other route takes.
    ///
    /// The key in `token_file` is long lived and no tenant route accepts it: `POST
    /// /v1/session` is the only route that does, and it answers a token good for an hour.
    /// Presenting the key itself to a route that wants a session is answered "this is not
    /// a session token", which is exactly what the first hosted run hit on 29 December.
    /// The key is read from the file on every exchange, so a rotated key needs no restart.
    fn session(&self) -> Result<String, String> {
        if let Some(live) = self.session.lock().expect("not poisoned").as_ref() {
            if live.good_until > Instant::now() {
                return Ok(live.token.clone());
            }
        }
        let key = read_token(&self.token_file)?;
        let url = format!("{}/v1/session", self.base);
        let mut response = agent(self.timeout_ms)
            .post(&url)
            .header("authorization", &format!("Bearer {key}"))
            .send_empty()
            .map_err(|e| transport(&url, e))?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap_or_default();
        let answer = Self::answer(status, &text)?;
        let token = answer
            .get("session_token")
            .and_then(Value::as_str)
            .ok_or("the control plane answered the session route without a session_token")?
            .to_string();
        // A minute is taken off whatever it says, so a run that starts in the last seconds
        // of a session does not report its first step into a token that has just died.
        let seconds = answer
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(3600)
            .saturating_sub(60);
        *self.session.lock().expect("not poisoned") = Some(Session {
            token: token.clone(),
            good_until: Instant::now() + Duration::from_secs(seconds),
        });
        Ok(token)
    }

    /// One answer, read the same way wherever it came from.
    fn answer(status: u16, text: &str) -> Result<Value, String> {
        if !(200..300).contains(&status) {
            // The control plane's own sentence about why, which is written to be read by
            // the person at the keyboard and carries no secret.
            let message = serde_json::from_str::<Value>(text)
                .ok()
                .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| text.trim().to_string());
            return Err(format!("{status}: {message}"));
        }
        serde_json::from_str(text).map_err(|e| format!("the answer is not JSON: {e}"))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let url = format!("{}{path}", self.base);
        let mut status = 0;
        let mut text = String::new();
        // Twice at most: a session can expire between one step and the next, and a run
        // that fails halfway because an hour passed would leave a plan part done for a
        // reason that has nothing to do with the estates.
        for attempt in 0..2 {
            let token = self.session()?;
            let mut response = send(&agent(self.timeout_ms), method, &url, &token, body)
                .map_err(|e| transport(&url, e))?;
            status = response.status().as_u16();
            text = response.body_mut().read_to_string().unwrap_or_default();
            if status != 401 || attempt == 1 {
                break;
            }
            *self.session.lock().expect("not poisoned") = None;
        }
        Self::answer(status, &text)
    }

    pub fn request_plan(&self, body: &Value) -> Result<Value, String> {
        self.call("POST", "/v1/revocations", Some(body))
    }

    /// What is waiting for this executor.
    ///
    /// An executor key reads a plan by its identifier and reports a step, and until this
    /// route existed it could not find out that a plan existed at all: the queue is
    /// inside the control plane, so a promoted plan waited for somebody to type its
    /// identifier on the machine holding the credentials. The answer carries identifiers
    /// and states, never a plan document: the signed bytes come from `/plan` and are
    /// verified against the trust root installed out of band, so nothing here is trusted
    /// beyond "look at this one".
    pub fn work(&self) -> Result<Vec<Waiting>, String> {
        let value = self.call("GET", "/v1/executor/work", None)?;
        let list = value
            .get("work")
            .and_then(Value::as_array)
            .ok_or("the control plane answered without a work list")?;
        let mut waiting = Vec::new();
        for item in list {
            let plan_id = item
                .get("plan_id")
                .and_then(Value::as_str)
                .ok_or("a waiting plan arrived with no identifier")?;
            let steps = item.get("steps").and_then(|steps| match steps {
                Value::Array(list) => Some(
                    list.iter()
                        .filter_map(|step| match step {
                            Value::String(id) => Some(id.clone()),
                            other => other
                                .get("step_id")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                        })
                        .collect(),
                ),
                _ => None,
            });
            waiting.push(Waiting {
                plan_id: plan_id.to_string(),
                steps,
                state: item
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        Ok(waiting)
    }

    pub fn read(&self, plan_id: &str) -> Result<Value, String> {
        self.call("GET", &format!("/v1/revocations/{plan_id}"), None)
    }

    /// Promotes a preview to a run. The typed target goes with it, because the guardrail
    /// is checked where the plan is, not where the typing happened.
    ///
    /// The member is `confirm_target`. It was `typed_target` here until 31 December 2026,
    /// and the live service has always read `confirm_target`, so every promote from this
    /// client was refused with `target_mismatch` and a sentence saying the name did not
    /// match the name that had in fact been sent. Found by promoting against the live
    /// service for the first time. The console never hit it, having always sent the other
    /// name, and nothing compared the two because CONTRACT.md named neither. The service's
    /// own published docs/openapi.yaml does name it, required and with an example, so this
    /// client was wrong against what we publish and not only against what is deployed.
    pub fn execute(&self, plan_id: &str, confirm_target: &str) -> Result<Value, String> {
        self.call(
            "POST",
            &format!("/v1/revocations/{plan_id}/execute"),
            Some(&serde_json::json!({ "confirm_target": confirm_target })),
        )
    }

    pub fn cancel(&self, plan_id: &str) -> Result<Value, String> {
        self.call("POST", &format!("/v1/revocations/{plan_id}/cancel"), None)
    }

    pub fn signed_plan(&self, plan_id: &str) -> Result<Plan, String> {
        let value = self.call("GET", &format!("/v1/revocations/{plan_id}/plan"), None)?;
        Plan::from_json(&value.to_string())
    }

    // There was a `trust_root()` here that fetched `/v1/trust-root`. It was removed on
    // 27 December 2026 and should not come back. Nothing called it, and the only thing it
    // could usefully have been used for is the one thing it must never be used for:
    // verifying a plan against keys fetched from the service that signed the plan. That
    // proves only that the answer agrees with itself, and whoever could serve a forged
    // list could sign it too. The executor verifies against `switch.trust_root`, the file
    // the operator installed out of band, and a rotation arrives the same way.

    pub fn report(&self, result: &StepResult) -> Result<Value, String> {
        let body = serde_json::to_value(result).map_err(|e| e.to_string())?;
        self.call(
            "POST",
            &format!(
                "/v1/revocations/{}/steps/{}/result",
                result.plan_id, result.step_id
            ),
            Some(&body),
        )
    }
}

impl ControlPlane {
    /// The settlement sentence, once the control plane has sent one. It arrives with the
    /// answer to the step that settles the run, so it is only here after the last report.
    pub fn settlement(&self) -> Option<String> {
        self.settlement.lock().expect("settlement lock").clone()
    }
}

impl Reporter for ControlPlane {
    fn report(&self, result: &StepResult) -> Result<(), String> {
        let answer = ControlPlane::report(self, result)?;
        // The engine answers with `message: { code, message }` where a run has settled,
        // and some callers flatten it to a string. Both are read, neither is rewritten.
        let said = answer.get("message").and_then(|value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Object(_) => value
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        });
        if let Some(said) = said {
            *self.settlement.lock().expect("settlement lock") = Some(said.to_string());
        }
        Ok(())
    }
}

/// Percent-encoding for a path segment or a query value. An agent identifier is a URI and
/// carries characters that would otherwise change what is being asked for.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_identifier_is_encoded_into_a_path() {
        assert_eq!(
            encode("spiffe://acme.example/ns/prod/agent/refund-bot"),
            "spiffe%3A%2F%2Facme.example%2Fns%2Fprod%2Fagent%2Frefund-bot"
        );
    }
}

#[cfg(test)]
mod url_tests {
    use super::host_and_port;

    #[test]
    fn a_plain_https_address_carries_its_default_port() {
        assert_eq!(
            host_and_port("https://api.provaneo.com/v1/session"),
            Some(("api.provaneo.com".to_string(), 443))
        );
        assert_eq!(
            host_and_port("http://127.0.0.1/admin/v1/agents"),
            Some(("127.0.0.1".to_string(), 80))
        );
    }

    #[test]
    fn a_port_in_the_address_wins_and_a_v6_host_keeps_its_colons() {
        assert_eq!(
            host_and_port("http://127.0.0.1:8080/admin"),
            Some(("127.0.0.1".to_string(), 8080))
        );
        assert_eq!(
            host_and_port("https://[2606:4700:3033::ac43:a3bd]:443/healthz"),
            Some(("2606:4700:3033::ac43:a3bd".to_string(), 443))
        );
        assert_eq!(
            host_and_port("https://[2606:4700:3033::ac43:a3bd]/healthz"),
            Some(("2606:4700:3033::ac43:a3bd".to_string(), 443))
        );
    }
}
