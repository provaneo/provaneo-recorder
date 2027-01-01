//! The switch's own interface on the gateway.
//!
//! One job: let the customer's revocation executor disable an agent's registration, put
//! it back, and read it. It listens on an address of its own rather than on a path under
//! the traffic the gateway forwards, so that nothing an agent can reach can switch
//! another agent off, and so that an operator can keep it off the network the agents are
//! on.
//!
//! It is only served in a mediating shape. A tap cannot refuse a call, so a tap cannot
//! carry a switch, and saying so is better than offering one that does nothing.

use crate::revocations::{Entry, Revocations};
use crate::{full, Body, Hooks};
use http_body_util::BodyExt;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
pub struct Admin {
    pub listen: SocketAddr,
    /// Compared in full, and never printed. Read from a file by the recorder, so it is
    /// not in the process list.
    pub token: String,
}

struct State {
    admin: Admin,
    revocations: Arc<Revocations>,
    hooks: Arc<dyn Hooks>,
}

/// Serves until the process stops. The caller spawns this beside the proxy.
pub async fn run(admin: Admin, revocations: Arc<Revocations>, hooks: Arc<dyn Hooks>) {
    let listener = match TcpListener::bind(admin.listen).await {
        Ok(listener) => listener,
        Err(e) => {
            hooks.note(&format!(
                "the switch interface could not listen on {}: {e}. This gateway cannot be \
                 switched off from the outside until that is fixed",
                admin.listen
            ));
            return;
        }
    };
    hooks.note(&format!(
        "the switch interface is listening on http://{}",
        admin.listen
    ));
    let state = Arc::new(State {
        admin,
        revocations,
        hooks,
    });
    loop {
        let Ok((stream, _peer)) = listener.accept().await else {
            continue;
        };
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |request| answer(Arc::clone(&state), request));
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

async fn answer(
    state: Arc<State>,
    request: Request<Incoming>,
) -> Result<Response<Body>, std::convert::Infallible> {
    Ok(route(state, request).await)
}

async fn route(state: Arc<State>, request: Request<Incoming>) -> Response<Body> {
    let (parts, body) = request.into_parts();

    let presented = parts
        .headers
        .get(hyper::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(presented, &state.admin.token) {
        return reply(
            StatusCode::FORBIDDEN,
            json!({ "error": "this token may not change a registration" }),
        );
    }

    let path = parts.uri.path().to_string();
    let Some(agent) = agent_in(&path) else {
        return reply(
            StatusCode::NOT_FOUND,
            json!({ "error": "the switch interface serves /admin/v1/agents/{agent_id}/registration" }),
        );
    };

    match parts.method {
        hyper::Method::GET => match state.revocations.get(&agent) {
            Some(entry) => reply(
                StatusCode::OK,
                json!({
                    "agent_id": agent,
                    "revoked": entry.revoked,
                    "plan_id": entry.plan_id,
                    "at": entry.at,
                }),
            ),
            // This gateway holds nothing about the agent, so nothing it forwards is
            // being refused for it. Said as not found rather than as a false "active".
            None => reply(
                StatusCode::NOT_FOUND,
                json!({
                    "agent_id": agent,
                    "error": "this gateway holds no registration for that agent"
                }),
            ),
        },
        hyper::Method::PUT => {
            let Ok(collected) = body.collect().await else {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "the body could not be read" }),
                );
            };
            let parsed: Value = match serde_json::from_slice(&collected.to_bytes()) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return reply(
                        StatusCode::BAD_REQUEST,
                        json!({ "error": format!("the body is not JSON: {e}") }),
                    )
                }
            };
            let Some(revoked) = parsed.get("revoked").and_then(Value::as_bool) else {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({ "error": "the body says `revoked`, true or false" }),
                );
            };
            let plan_id = parsed
                .get("plan_id")
                .and_then(Value::as_str)
                .map(str::to_string);
            let entry = Entry {
                revoked,
                plan_id: plan_id.clone(),
                at: recorder_core::time::now(),
            };
            if let Err(e) = state.revocations.set(&agent, entry) {
                // The list could not be written, so a restart would let the agent back
                // in. Answering with success here is exactly the lie the product is
                // built not to tell.
                state.hooks.note(&format!(
                    "the switch could not write its list, so nothing was changed: {e}"
                ));
                return reply(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({
                        "error": "the revocation list could not be written, so nothing was changed"
                    }),
                );
            }
            state.hooks.note(&if revoked {
                format!(
                    "{agent} is switched off at this gateway. Every call it makes through here \
                     is refused from now on{}",
                    plan_id
                        .as_ref()
                        .map(|id| format!(", under plan {id}"))
                        .unwrap_or_default()
                )
            } else {
                format!("{agent} may call through this gateway again")
            });
            reply(
                StatusCode::OK,
                json!({ "agent_id": agent, "revoked": revoked }),
            )
        }
        _ => reply(
            StatusCode::METHOD_NOT_ALLOWED,
            json!({ "error": "GET to read a registration, PUT to change it" }),
        ),
    }
}

/// `/admin/v1/agents/{agent_id}/registration`, where the identifier is percent-encoded
/// because an agent identifier is a URI and carries slashes of its own.
fn agent_in(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/admin/v1/agents/")?;
    let agent = rest.strip_suffix("/registration")?;
    if agent.is_empty() {
        return None;
    }
    Some(percent_decode(agent))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Compares in a time that does not depend on how much of the token is right.
fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() || b.is_empty() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

fn reply(status: StatusCode, body: Value) -> Response<Body> {
    let text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".into());
    Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, "application/json")
        .body(full(bytes::Bytes::from(text)))
        .expect("a response with a body builds")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_identifier_survives_the_path() {
        assert_eq!(
            agent_in("/admin/v1/agents/spiffe%3A%2F%2Facme%2Fagent%2Fa/registration").as_deref(),
            Some("spiffe://acme/agent/a")
        );
        assert_eq!(
            agent_in("/admin/v1/agents/plain-name/registration").as_deref(),
            Some("plain-name")
        );
        assert_eq!(agent_in("/admin/v1/agents//registration"), None);
        assert_eq!(agent_in("/admin/v1/agents/a"), None);
        assert_eq!(agent_in("/healthz"), None);
    }

    #[test]
    fn a_wrong_token_is_not_accepted_and_an_empty_one_never_is() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("ab", "abc"));
        assert!(!constant_time_eq("", ""));
    }
}
