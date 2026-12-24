//! Forwarding a call and writing down what it was.
//!
//! The order of events is the whole design. A request arrives; as much of it as the cap
//! allows is read so that it can be understood; the action is put to the customer's own
//! rules; and only then is it forwarded. The answer is passed back as it arrives, a
//! streamed answer frame by frame, and the receipt is finished when the answer is. Every
//! step that could make the caller wait for the recorder has been taken out of the path:
//! recording is a hand-off to a bounded queue and nothing more.

use crate::binding::{self, Call};
use crate::card;
use crate::sse::Watcher;
use crate::{client, full, Body, Counters, Hooks, Observation, Settings};
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Frame, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use recorder_core::adapters::a2a;
use recorder_core::record::{Decision, Observed};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Instant;
use tokio::net::TcpListener;

struct State {
    settings: Settings,
    hooks: Arc<dyn Hooks>,
    client: crate::Client,
    card: card::Shared,
    counters: Arc<Counters>,
}

pub(crate) async fn run(
    settings: Settings,
    hooks: Arc<dyn Hooks>,
) -> Result<Arc<Counters>, String> {
    let client = client(settings.upstream_timeout_ms)?;
    let card = card::shared();
    let counters = Arc::new(Counters::default());

    let card_uri = card::card_uri(&settings.upstream)?;
    {
        let hooks = Arc::clone(&hooks);
        tokio::spawn(card::keep_fresh(
            client.clone(),
            card_uri,
            Arc::clone(&card),
            settings.card_refresh_secs,
            move |line| hooks.note(&line),
        ));
    }

    let listener = TcpListener::bind(settings.listen)
        .await
        .map_err(|e| format!("{}: {e}", settings.listen))?;
    hooks.note(&format!(
        "listening on http://{} and forwarding to {}",
        settings.listen, settings.upstream
    ));

    let state = Arc::new(State {
        settings,
        hooks,
        client,
        card,
        counters: Arc::clone(&counters),
    });

    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stopped() => break,
        };
        let (stream, _peer) = match accepted {
            Ok(accepted) => accepted,
            // One refused connection is not a reason to stop forwarding every other.
            Err(e) => {
                state
                    .hooks
                    .note(&format!("a connection was not accepted: {e}"));
                continue;
            }
        };
        // Without this a streamed answer waits on the delayed-acknowledgement timer,
        // which measured as 44 ms added to every streamed call. The caller is an agent
        // waiting on another agent, so that wait is the recorder's and nobody else's.
        let _ = stream.set_nodelay(true);
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |request| handle(Arc::clone(&state), request));
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(TokioIo::new(stream), service)
                .await
            {
                // A caller that hangs up mid-stream is ordinary, so this is a note and
                // never a failure of the gateway.
                let _ = e;
            }
        });
    }

    Ok(counters)
}

/// Stop on the signals a service is stopped with. A receipt is on disk the moment it is
/// written, so a stop loses nothing that was recorded; what it ends is the summary.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = match signal(SignalKind::terminate()) {
            Ok(term) => term,
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

async fn handle(
    state: Arc<State>,
    request: Request<Incoming>,
) -> Result<Response<Body>, std::convert::Infallible> {
    Ok(match proxy(state, request).await {
        Ok(response) => response,
        // The gateway failing is not the agent failing, and the difference belongs in
        // the answer the caller gets.
        Err(e) => refusal(
            StatusCode::BAD_GATEWAY,
            "jsonrpc",
            None,
            "GATEWAY_FAILED",
            &e,
            None,
        ),
    })
}

async fn proxy(state: Arc<State>, request: Request<Incoming>) -> Result<Response<Body>, String> {
    let (parts, body) = request.into_parts();
    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());

    // Only a POST can be a send in either binding, so nothing else is read at all.
    let readable = parts.method == hyper::Method::POST;
    let (outgoing, parsed, above_cap) = if readable {
        match read_capped(body, state.settings.max_body_bytes).await? {
            Read::Buffered(bytes) => {
                let parsed = serde_json::from_slice::<Value>(&bytes).ok();
                (full(bytes), parsed, false)
            }
            Read::Oversize { prefix, rest } => (chained(prefix, rest), None, true),
        }
    } else {
        (body.boxed(), None, false)
    };

    let (method, transport, params) =
        match binding::classify(parts.method.as_str(), &path_and_query, parsed.as_ref()) {
            Call::Send {
                method,
                transport,
                params,
            } => (method, transport, params),
            Call::Other(reason) => {
                if above_cap {
                    state.counters.above_cap.fetch_add(1, Ordering::Relaxed);
                    state.hooks.note(&format!(
                        "a POST arrived with a body larger than the cap, so the gateway read \
                     it as {reason}. It was forwarded in full and not recorded."
                    ));
                }
                state
                    .counters
                    .passed_through
                    .fetch_add(1, Ordering::Relaxed);
                return forward(&state, parts, path_and_query, outgoing, None).await;
            }
        };

    let request_value = binding::as_request(&method, &params);
    let revision = binding::revision(header(&parts.headers, "a2a-version"), parts.uri.query());
    let context = a2a::Context {
        revision,
        transport: transport.to_string(),
        caller: caller(&state.settings, &parts.headers),
        callee: state
            .card
            .read()
            .expect("card lock")
            .as_ref()
            .map(card::Card::as_callee),
        principal: principal(&state.settings, &parts.headers),
        estate: state.settings.estate.clone(),
    };

    let pair = a2a::Pair {
        request: &request_value,
        response: None,
        latency_ms: None,
    };
    let mut observed = match a2a::observe(&context, &pair) {
        Ok(observed) => observed,
        Err(e) => {
            state.hooks.note(&format!("a send was not understood: {e}"));
            state
                .counters
                .passed_through
                .fetch_add(1, Ordering::Relaxed);
            return forward(&state, parts, path_and_query, outgoing, None).await;
        }
    };

    // The rules are evaluated before the call is forwarded, which is the only point at
    // which a decision can be acted on.
    let decision = state.hooks.decide(&observed);
    if let Some(stop) = refused(&state.settings, decision.as_ref()) {
        let started = Instant::now();
        let rule = decision.as_ref().and_then(|d| d.matched.first().cloned());
        observed.outcome = json!({
            "status": "failed",
            "error_class": stop.class,
            "code": stop.code,
            "latency_ms": started.elapsed().as_millis() as u64,
        });
        state.hooks.record(Observation { observed, decision });
        state.counters.observed.fetch_add(1, Ordering::Relaxed);
        state.counters.refused.fetch_add(1, Ordering::Relaxed);
        return Ok(refusal(
            StatusCode::FORBIDDEN,
            transport,
            parsed.as_ref().and_then(|body| body.get("id")).cloned(),
            "POLICY_DENIED",
            stop.message,
            rule,
        ));
    }

    forward(
        &state,
        parts,
        path_and_query,
        outgoing,
        Some(Pending {
            observed,
            decision,
            transport,
        }),
    )
    .await
}

/// An observation waiting for the answer that finishes it.
struct Pending {
    observed: Observed,
    decision: Option<Decision>,
    transport: &'static str,
}

async fn forward(
    state: &Arc<State>,
    parts: hyper::http::request::Parts,
    path_and_query: String,
    body: Body,
    pending: Option<Pending>,
) -> Result<Response<Body>, String> {
    let uri = upstream_uri(&state.settings.upstream, &path_and_query)?;
    let mut upstream = Request::builder().method(parts.method.clone()).uri(uri);
    {
        let headers = upstream.headers_mut().expect("a fresh builder has headers");
        copy_headers(&parts.headers, headers);
    }
    let upstream = upstream.body(body).map_err(|e| e.to_string())?;

    let started = Instant::now();
    let sent = tokio::time::timeout(
        std::time::Duration::from_millis(state.settings.upstream_timeout_ms),
        state.client.request(upstream),
    )
    .await;
    state.counters.forwarded.fetch_add(1, Ordering::Relaxed);

    let response = match sent {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => return Ok(unreachable(state, pending, started, &e.to_string())),
        Err(_) => {
            return Ok(unreachable(
                state,
                pending,
                started,
                "the called agent did not answer within the timeout",
            ))
        }
    };

    let (head, body) = response.into_parts();
    let Some(pending) = pending else {
        return Ok(rebuild(head, body.boxed()));
    };

    // A streamed answer is handed back frame by frame and read in passing. Holding it
    // until the task finished would turn a stream into a wait, which is the one thing a
    // component in the path must never do to the thing it is watching.
    if is_event_stream(&head) {
        let tapped = Tapped {
            inner: body,
            watcher: Watcher::default(),
            finish: Some(Finish {
                hooks: Arc::clone(&state.hooks),
                counters: Arc::clone(&state.counters),
                observed: pending.observed,
                decision: pending.decision,
                started,
            }),
        };
        return Ok(rebuild(head, BodyExt::boxed(tapped)));
    }

    let bytes = body
        .collect()
        .await
        .map_err(|e| format!("the called agent's answer could not be read: {e}"))?
        .to_bytes();
    let answer = answer_value(pending.transport, head.status, &bytes);
    let mut observed = pending.observed;
    a2a::answered(
        &mut observed,
        &a2a::Pair {
            request: &Value::Null,
            response: answer.as_ref(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
        },
    );
    state.hooks.record(Observation {
        observed,
        decision: pending.decision,
    });
    state.counters.observed.fetch_add(1, Ordering::Relaxed);
    Ok(rebuild(head, full(bytes)))
}

/// The answer in the shape the adapter reads: a JSON-RPC envelope. The HTTP+JSON binding
/// answers with the result itself and puts errors in the status code, so its answer is
/// wrapped here and the error is marked as an HTTP one rather than a JSON-RPC one.
fn answer_value(transport: &str, status: StatusCode, bytes: &[u8]) -> Option<Value> {
    let parsed = serde_json::from_slice::<Value>(bytes).ok();
    if transport == "jsonrpc" {
        return parsed;
    }
    if status.is_success() {
        return Some(json!({ "result": parsed.unwrap_or(json!({})) }));
    }
    let mut error = json!({ "code": status.as_u16(), "class": "http_error" });
    if let Some(status_text) = parsed
        .as_ref()
        .and_then(|body| body.get("error"))
        .and_then(|e| e.get("status"))
        .and_then(Value::as_str)
    {
        error["status"] = json!(status_text);
    }
    Some(json!({ "error": error }))
}

fn unreachable(
    state: &Arc<State>,
    pending: Option<Pending>,
    started: Instant,
    reason: &str,
) -> Response<Body> {
    state.counters.unreachable.fetch_add(1, Ordering::Relaxed);
    if let Some(pending) = pending {
        let mut observed = pending.observed;
        // The call was made and never arrived. That is not a failure of the action and
        // not a success: nobody observed how it went.
        observed.outcome = json!({
            "status": "unknown",
            "error_class": "upstream_unreachable",
            "latency_ms": started.elapsed().as_millis() as u64,
        });
        state.hooks.record(Observation {
            observed,
            decision: pending.decision,
        });
        state.counters.observed.fetch_add(1, Ordering::Relaxed);
    }
    state
        .hooks
        .note(&format!("the called agent could not be reached: {reason}"));
    refusal(
        StatusCode::BAD_GATEWAY,
        "jsonrpc",
        None,
        "UPSTREAM_UNREACHABLE",
        reason,
        None,
    )
}

fn rebuild(head: hyper::http::response::Parts, body: Body) -> Response<Body> {
    let mut response = Response::builder().status(head.status);
    {
        let headers = response.headers_mut().expect("a fresh builder has headers");
        for (name, value) in head.headers.iter() {
            if !hop_by_hop(name.as_str()) {
                headers.insert(name.clone(), value.clone());
            }
        }
    }
    response.body(body).expect("a response with a body builds")
}

struct Stop {
    class: &'static str,
    code: &'static str,
    message: &'static str,
}

/// Whether this call is refused, and why. Only ever true in enforced mode: in observed
/// mode a deny is recorded beside an action that went ahead, and that pairing is the
/// finding rather than a contradiction.
fn refused(settings: &Settings, decision: Option<&Decision>) -> Option<Stop> {
    if !settings.enforce {
        return None;
    }
    match decision.map(|d| d.decision.as_str()) {
        Some("deny") => Some(Stop {
            class: "refused_by_policy",
            code: "deny",
            message: "a rule in your policy bundle denied this call, so the gateway did not \
                      forward it.",
        }),
        Some("not_evaluated") if settings.fail_closed => Some(Stop {
            class: "refused_policy_not_evaluated",
            code: "not_evaluated",
            message: "your rules could not be evaluated for this call and the gateway is \
                      configured to fail closed, so it did not forward it.",
        }),
        // No engine at all cannot reach here: enforced mode requires a bundle, and the
        // configuration refuses to load without one.
        _ => None,
    }
}

fn refusal(
    status: StatusCode,
    transport: &str,
    id: Option<Value>,
    reason: &str,
    message: &str,
    rule: Option<String>,
) -> Response<Body> {
    let mut metadata = serde_json::Map::new();
    if let Some(rule) = rule {
        metadata.insert("rule".into(), json!(rule));
    }
    let body = if transport == "jsonrpc" {
        json!({
            "jsonrpc": "2.0",
            "id": id.unwrap_or(Value::Null),
            // The implementation-defined server error range of JSON-RPC 2.0. This is not
            // an A2A error: the called agent never saw the call, and saying so with one
            // of A2A's own error codes would put the refusal on the wrong party.
            "error": {
                "code": -32000,
                "message": message,
                "data": { "reason": reason, "domain": "provaneo.com", "metadata": metadata },
            }
        })
    } else {
        json!({
            "error": {
                "code": status.as_u16(),
                "status": if status == StatusCode::FORBIDDEN { "PERMISSION_DENIED" } else { "UNAVAILABLE" },
                "message": message,
                "details": [{
                    "@type": "type.googleapis.com/google.rpc.ErrorInfo",
                    "reason": reason,
                    "domain": "provaneo.com",
                    "metadata": metadata,
                }],
            }
        })
    };
    let bytes = Bytes::from(serde_json::to_vec(&body).expect("an error object serialises"));
    Response::builder()
        .status(status)
        .header(
            hyper::header::CONTENT_TYPE,
            if transport == "jsonrpc" {
                "application/json"
            } else {
                "application/a2a+json"
            },
        )
        .body(full(bytes))
        .expect("a refusal builds")
}

/// Who the call is made for. The header is read only where the operator named one, and
/// the record says where the value came from, because nothing on this path can check it:
/// A2A carries no human identity and the gateway is not an identity provider.
fn principal(settings: &Settings, headers: &hyper::HeaderMap) -> Value {
    let Some(name) = &settings.principal_header else {
        return settings.principal.clone();
    };
    match header(headers, &name.to_ascii_lowercase()).filter(|value| !value.trim().is_empty()) {
        Some(subject) => json!({
            "type": "human",
            "subject": subject.trim(),
            "declared_by": format!("request_header:{name}"),
        }),
        None => settings.principal.clone(),
    }
}

fn caller(settings: &Settings, headers: &hyper::HeaderMap) -> Option<Value> {
    if let Some(name) = &settings.caller_header {
        if let Some(value) =
            header(headers, &name.to_ascii_lowercase()).filter(|value| !value.trim().is_empty())
        {
            return Some(
                json!({ "name": value.trim(), "declared_by": format!("request_header:{name}") }),
            );
        }
    }
    settings
        .caller_name
        .as_ref()
        .map(|name| json!({ "name": name }))
}

fn header<'a>(headers: &'a hyper::HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn is_event_stream(head: &hyper::http::response::Parts) -> bool {
    head.headers
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.starts_with("text/event-stream"))
        .unwrap_or(false)
}

fn upstream_uri(base: &Uri, path_and_query: &str) -> Result<Uri, String> {
    let prefix = base.path().trim_end_matches('/');
    let mut parts = base.clone().into_parts();
    parts.path_and_query = Some(
        format!("{prefix}{path_and_query}")
            .parse()
            .map_err(|e| format!("{e}"))?,
    );
    Uri::from_parts(parts).map_err(|e| format!("{e}"))
}

/// Headers that belong to one hop and must not be forwarded (RFC 9110 section 7.6.1).
fn hop_by_hop(name: &str) -> bool {
    matches!(
        name,
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "host"
    )
}

/// Every header the caller sent, less the ones that belong to this hop alone.
///
/// The headers that declare who a call is for are forwarded like any other. They are the
/// caller's own, the gateway did not invent them, and a delegation that passes through
/// several agents needs that name to travel: without it the first recorder names the
/// person and every recorder after it records that nobody was named. Each agent still
/// has to put the header on its own outgoing call, because nothing in the path can do
/// that for it.
fn copy_headers(from: &hyper::HeaderMap, to: &mut hyper::HeaderMap) {
    let named: Vec<String> = from
        .get(hyper::header::CONNECTION)
        .and_then(|value| value.to_str().ok())
        .map(|value| {
            value
                .split(',')
                .map(|name| name.trim().to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default();
    for (name, value) in from.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if hop_by_hop(&lower) || named.contains(&lower) {
            continue;
        }
        to.append(
            HeaderName::from_bytes(name.as_str().as_bytes()).expect("a valid header name"),
            HeaderValue::from_bytes(value.as_bytes()).expect("a valid header value"),
        );
    }
}

enum Read {
    Buffered(Bytes),
    Oversize {
        prefix: VecDeque<Bytes>,
        rest: Incoming,
    },
}

/// Read up to the cap, then stop reading and keep what is left as a stream.
///
/// A body above the cap is forwarded in full and is not recorded, because the gateway
/// cannot write down what it has not read. The alternative, reading whatever arrives,
/// is how a component beside somebody else's agent grows without a ceiling.
async fn read_capped(mut body: Incoming, cap: usize) -> Result<Read, String> {
    let mut collected: VecDeque<Bytes> = VecDeque::new();
    let mut total = 0usize;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| format!("the request body could not be read: {e}"))?;
        if let Ok(data) = frame.into_data() {
            total += data.len();
            collected.push_back(data);
            if total > cap {
                return Ok(Read::Oversize {
                    prefix: collected,
                    rest: body,
                });
            }
        }
    }
    let mut bytes = Vec::with_capacity(total);
    for chunk in collected {
        bytes.extend_from_slice(&chunk);
    }
    Ok(Read::Buffered(Bytes::from(bytes)))
}

fn chained(prefix: VecDeque<Bytes>, rest: Incoming) -> Body {
    BodyExt::boxed(Chained { prefix, rest })
}

/// What was already read, then the rest of the stream. Used only for a body above the
/// cap, so that forwarding it costs no more memory than the part already held.
struct Chained {
    prefix: VecDeque<Bytes>,
    rest: Incoming,
}

impl hyper::body::Body for Chained {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let this = self.get_mut();
        if let Some(chunk) = this.prefix.pop_front() {
            return Poll::Ready(Some(Ok(Frame::data(chunk))));
        }
        Pin::new(&mut this.rest).poll_frame(cx)
    }
}

struct Finish {
    hooks: Arc<dyn Hooks>,
    counters: Arc<Counters>,
    observed: Observed,
    decision: Option<Decision>,
    started: Instant,
}

/// A streamed answer on its way back to the caller, read as it passes.
struct Tapped {
    inner: Incoming,
    watcher: Watcher,
    finish: Option<Finish>,
}

impl Tapped {
    /// Called when the stream ends, and also when the caller hangs up before it does.
    /// Both are endings, and the second is recorded as what it is: an answer nobody saw
    /// the end of.
    fn complete(&mut self) {
        let Some(finish) = self.finish.take() else {
            return;
        };
        let mut observed = finish.observed;
        observed.outcome = self
            .watcher
            .outcome(finish.started.elapsed().as_millis() as u64);
        if let Some(task_id) = self.watcher.task_id() {
            a2a::note(&mut observed, "task_id", task_id);
        }
        if let Some(context_id) = self.watcher.context_id() {
            a2a::note(&mut observed, "session_id", context_id);
        }
        finish.hooks.record(Observation {
            observed,
            decision: finish.decision,
        });
        finish.counters.observed.fetch_add(1, Ordering::Relaxed);
    }
}

impl hyper::body::Body for Tapped {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let this = self.get_mut();
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    this.watcher.push(data);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.complete();
                Poll::Ready(Some(Err(e)))
            }
            Poll::Ready(None) => {
                this.complete();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for Tapped {
    fn drop(&mut self) {
        self.complete();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            listen: "127.0.0.1:0".parse().unwrap(),
            upstream: "http://agent.example.com/a2a".parse().unwrap(),
            estate: "partner-agents".into(),
            principal: json!({ "type": "system" }),
            principal_header: Some("X-Provaneo-Principal".into()),
            caller_header: Some("X-Provaneo-Agent".into()),
            caller_name: None,
            enforce: false,
            fail_closed: false,
            max_body_bytes: 1024,
            upstream_timeout_ms: 1000,
            card_refresh_secs: 0,
        }
    }

    fn headers(pairs: &[(&str, &str)]) -> hyper::HeaderMap {
        let mut headers = hyper::HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                HeaderName::from_bytes(name.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        headers
    }

    #[test]
    fn a_declared_principal_says_which_header_declared_it() {
        let principal = principal(&settings(), &headers(&[("x-provaneo-principal", "kapil")]));
        assert_eq!(
            principal,
            json!({
                "type": "human",
                "subject": "kapil",
                "declared_by": "request_header:X-Provaneo-Principal",
            })
        );
    }

    #[test]
    fn a_request_that_declares_nobody_falls_back_to_the_configuration() {
        assert_eq!(
            principal(&settings(), &headers(&[])),
            json!({ "type": "system" })
        );
        let mut settings = settings();
        settings.principal_header = None;
        assert_eq!(
            principal(&settings, &headers(&[("x-provaneo-principal", "kapil")])),
            json!({ "type": "system" }),
            "a header nobody configured must not become a principal"
        );
    }

    #[test]
    fn the_hops_own_headers_do_not_travel_and_the_callers_do() {
        let from = headers(&[
            ("x-provaneo-principal", "kapil"),
            ("authorization", "Bearer t"),
            ("host", "gateway.internal"),
            ("transfer-encoding", "chunked"),
            ("a2a-version", "1.0"),
        ]);
        let mut to = hyper::HeaderMap::new();
        copy_headers(&from, &mut to);
        assert!(
            to.get("host").is_none(),
            "the hop's own host must not travel"
        );
        assert!(to.get("transfer-encoding").is_none());
        assert_eq!(to.get("authorization").unwrap(), "Bearer t");
        assert_eq!(to.get("a2a-version").unwrap(), "1.0");
        // The declared principal travels, so that the next recorder in a delegation can
        // name the same person rather than record that nobody was named.
        assert_eq!(to.get("x-provaneo-principal").unwrap(), "kapil");
    }

    #[test]
    fn the_callers_path_is_kept_under_the_upstream_prefix() {
        let base: Uri = "http://agent.example.com/a2a".parse().unwrap();
        assert_eq!(
            upstream_uri(&base, "/message:send?A2A-Version=1.0")
                .unwrap()
                .to_string(),
            "http://agent.example.com/a2a/message:send?A2A-Version=1.0"
        );
        let bare: Uri = "http://agent.example.com/".parse().unwrap();
        assert_eq!(
            upstream_uri(&bare, "/rpc").unwrap().to_string(),
            "http://agent.example.com/rpc"
        );
    }

    #[test]
    fn nothing_is_refused_unless_the_customer_asked_for_enforcement() {
        let deny = Decision {
            decision: "deny".into(),
            reason: None,
            bundle_id: "b".into(),
            bundle_digest: "sha256:0".into(),
            bundle_version: "1".into(),
            matched: vec!["no-payments".into()],
            engine: "cedar".into(),
            evaluated_in_us: 10,
            obligations: vec![],
        };
        assert!(refused(&settings(), Some(&deny)).is_none());

        let mut enforcing = settings();
        enforcing.enforce = true;
        assert_eq!(
            refused(&enforcing, Some(&deny)).map(|s| s.class),
            Some("refused_by_policy")
        );

        let undecided = Decision {
            decision: "not_evaluated".into(),
            ..deny.clone()
        };
        assert!(
            refused(&enforcing, Some(&undecided)).is_none(),
            "fail_open means an undecided call goes ahead"
        );
        enforcing.fail_closed = true;
        assert_eq!(
            refused(&enforcing, Some(&undecided)).map(|s| s.class),
            Some("refused_policy_not_evaluated")
        );
    }

    #[test]
    fn an_http_json_error_is_recorded_as_an_http_error_and_not_a_json_rpc_one() {
        let answer = answer_value(
            "rest",
            StatusCode::NOT_FOUND,
            br#"{"error":{"code":404,"status":"NOT_FOUND"}}"#,
        )
        .unwrap();
        let outcome = a2a::outcome(&a2a::Pair {
            request: &Value::Null,
            response: Some(&answer),
            latency_ms: Some(4),
        });
        assert_eq!(outcome["status"], json!("failed"));
        assert_eq!(outcome["error_class"], json!("http_error"));
        assert_eq!(outcome["code"], json!("404"));
    }

    #[test]
    fn an_http_json_success_is_wrapped_so_the_task_state_is_found() {
        let answer = answer_value(
            "rest",
            StatusCode::OK,
            br#"{"task":{"id":"t1","status":{"state":"TASK_STATE_COMPLETED"}}}"#,
        )
        .unwrap();
        let outcome = a2a::outcome(&a2a::Pair {
            request: &Value::Null,
            response: Some(&answer),
            latency_ms: Some(4),
        });
        assert_eq!(outcome["status"], json!("succeeded"));
        assert_eq!(outcome["code"], json!("TASK_STATE_COMPLETED"));
    }
}
