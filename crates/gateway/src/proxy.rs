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
use crate::mcp;
use crate::sse;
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
    /// What the called agent published about itself, where it is an agent.
    card: card::Shared,
    /// What the tool server behind this gateway has said about itself, where it is a
    /// tool server. One gateway stands in front of one of them, so one of these is
    /// enough, and a tool definition belongs to the server rather than to a caller.
    learned: mcp::Shared,
    /// The address traffic is forwarded to, which is what names a server that the
    /// current revision of MCP gives no way to name.
    address: String,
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

    if let Some(admin) = settings.admin.clone() {
        tokio::spawn(crate::admin::run(
            admin,
            Arc::clone(&settings.revocations),
            Arc::clone(&hooks),
        ));
    }

    let listener = TcpListener::bind(settings.listen)
        .await
        .map_err(|e| format!("{}: {e}", settings.listen))?;
    hooks.note(&format!(
        "listening on http://{} and forwarding to {}",
        settings.listen, settings.upstream
    ));

    let address = settings
        .upstream
        .authority()
        .map(|authority| authority.to_string())
        .unwrap_or_default();
    let state = Arc::new(State {
        settings,
        hooks,
        client,
        card,
        learned: mcp::shared(),
        address,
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
    // `overflow = "stop"` means recording has to continue or nothing does. Checked before
    // the body is read, so a refusal costs nothing and nothing reaches the upstream.
    if state.hooks.recording_stopped() {
        state
            .counters
            .refused_not_recording
            .fetch_add(1, Ordering::Relaxed);
        drop(body);
        return Ok(refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            if mcp::speaks_mcp(
                [
                    header(&parts.headers, mcp::METHOD_HEADER),
                    header(&parts.headers, mcp::PROTOCOL_HEADER),
                ],
                None,
            ) {
                "jsonrpc"
            } else {
                "http"
            },
            None,
            "refused_not_recording",
            "this gateway can no longer record, and its spool overflow policy is `stop`, so \
             it is not forwarding calls either.",
            None,
        ));
    }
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

    let plan = if mcp::speaks_mcp(
        [
            header(&parts.headers, mcp::METHOD_HEADER),
            header(&parts.headers, mcp::PROTOCOL_HEADER),
        ],
        parsed.as_ref(),
    ) {
        tool_call(&state, &parts, parsed.as_ref())
    } else {
        handover(&state, &parts, &path_and_query, parsed.as_ref())
    };

    let (mut observed, lens) = match plan {
        Plan::Record { observed, lens } => (observed, lens),
        // The answer to this one says what the server is and what it offers, which is
        // what lets a later call name both sides and carry a tool digest. It is read on
        // its way back and nothing is written for it: a handshake is not an action.
        Plan::Learn(request) => {
            state
                .counters
                .passed_through
                .fetch_add(1, Ordering::Relaxed);
            return forward(
                &state,
                parts,
                path_and_query,
                outgoing,
                Some(Follow::Learn(request)),
            )
            .await;
        }
        Plan::Pass(reason) => {
            if above_cap {
                state.counters.above_cap.fetch_add(1, Ordering::Relaxed);
                // The cap is there so that this process cannot be made to grow by
                // somebody else's traffic. It must not also be a way round the rules: a
                // body the gateway cannot read is a call it cannot evaluate, which is
                // the case the fail mode exists to answer. Closed means refuse it.
                if state.settings.fail_closed {
                    state.counters.refused.fetch_add(1, Ordering::Relaxed);
                    // A refusal with no receipt is a refusal the customer cannot show
                    // afterwards, which is the opposite of what this product is for.
                    let wire = if mcp::speaks_mcp(
                        [
                            header(&parts.headers, mcp::METHOD_HEADER),
                            header(&parts.headers, mcp::PROTOCOL_HEADER),
                        ],
                        None,
                    ) {
                        "jsonrpc"
                    } else {
                        "http"
                    };
                    state.hooks.record(unread(&state, &parts, wire, true));
                    state.counters.observed.fetch_add(1, Ordering::Relaxed);
                    state.hooks.note(
                        "a POST arrived with a body larger than the cap, so the gateway could \
                         not evaluate it. The configuration says fail closed, so it was \
                         refused and not forwarded.",
                    );
                    return Ok(refusal(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        if mcp::speaks_mcp(
                            [
                                header(&parts.headers, mcp::METHOD_HEADER),
                                header(&parts.headers, mcp::PROTOCOL_HEADER),
                            ],
                            None,
                        ) {
                            "jsonrpc"
                        } else {
                            "http"
                        },
                        None,
                        "refused_body_above_cap",
                        "the body is larger than this gateway reads, so your rules could not \
                         be evaluated for it and the gateway is configured to fail closed. It \
                         was not forwarded.",
                        None,
                    ));
                }
                // The call goes ahead, so the record matters more here than in the
                // refusal: an action nobody can account for afterwards is the one thing
                // a recorder must not allow, and the fail mode letting it past is not a
                // reason to let it past unrecorded as well.
                let wire = if mcp::speaks_mcp(
                    [
                        header(&parts.headers, mcp::METHOD_HEADER),
                        header(&parts.headers, mcp::PROTOCOL_HEADER),
                    ],
                    None,
                ) {
                    "jsonrpc"
                } else {
                    "http"
                };
                state.hooks.record(unread(&state, &parts, wire, false));
                state.counters.observed.fetch_add(1, Ordering::Relaxed);
                state.hooks.note(&format!(
                    "a POST arrived with a body larger than the cap, so the gateway read it \
                     as {reason}. It was forwarded in full and your rules were not evaluated \
                     for it, and a receipt says exactly that."
                ));
            }
            state
                .counters
                .passed_through
                .fetch_add(1, Ordering::Relaxed);
            return forward(&state, parts, path_and_query, outgoing, None).await;
        }
    };

    // A revocation is the operator's own instruction and not a policy outcome, so it is
    // acted on in observed mode as well as enforced mode. A customer who presses the
    // switch and then watches the next call go through would be right to stop believing
    // anything else this product says.
    //
    // It is checked here, after the call has been understood, so that the receipt for a
    // refused call still names the tool the agent was reaching for. An agent being
    // switched off is exactly when somebody wants to know what it tried to do next.
    let declared = caller(&state.settings, &parts.headers).and_then(|caller| {
        caller
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    if let Some(agent) = declared.as_deref() {
        if let Some(entry) = state.settings.revocations.is_revoked(agent) {
            let started = Instant::now();
            observed.outcome = json!({
                "status": "failed",
                "error_class": "refused_revoked",
                "code": "revoked",
                "latency_ms": started.elapsed().as_millis() as u64,
                "revoked_by_plan": entry.plan_id,
            });
            let decision = state.hooks.decide(&observed);
            state.hooks.record(Observation { observed, decision });
            state.counters.observed.fetch_add(1, Ordering::Relaxed);
            state
                .counters
                .refused_revoked
                .fetch_add(1, Ordering::Relaxed);
            return Ok(refusal(
                StatusCode::FORBIDDEN,
                lens.wire(),
                parsed.as_ref().and_then(|body| body.get("id")).cloned(),
                "AGENT_REVOKED",
                "this agent has been switched off at this gateway, so the call was not \
                 forwarded.",
                entry.plan_id.map(|plan| ("plan", plan)),
            ));
        }
    }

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
            lens.wire(),
            parsed.as_ref().and_then(|body| body.get("id")).cloned(),
            "POLICY_DENIED",
            stop.message,
            rule.map(|rule| ("rule", rule)),
        ));
    }

    forward(
        &state,
        parts,
        path_and_query,
        outgoing,
        Some(Follow::Record(Pending {
            observed,
            decision,
            lens,
        })),
    )
    .await
}

/// What the gateway intends to do with a request it has read.
// One of these lives for the length of one request, on the stack. Boxing the smaller
// members to even them up would buy a smaller value at the cost of an allocation in the
// path of every call, which is the wrong way round for a component that stands in it.
#[allow(clippy::large_enum_variant)]
enum Plan {
    /// A receipt is owed for this one, and the answer finishes it.
    Record { observed: Observed, lens: Lens },
    /// The answer teaches the gateway something, and nothing is recorded.
    Learn(Value),
    /// Nothing to record. Forwarded untouched, counted, and the reason kept.
    Pass(&'static str),
}

/// Which protocol a request was read as. One gateway can stand in front of either, and
/// the two are told apart per request rather than by a flag the operator has to set,
/// because nothing is shared between the operations they name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Lens {
    /// One agent handing work to another.
    A2a { transport: &'static str },
    /// An app reaching a tool server through a web address.
    Mcp,
}

impl Lens {
    /// The shape an answer and a refusal are written in. MCP has one binding over HTTP
    /// and it is JSON-RPC; A2A has two and the request says which was used.
    fn wire(&self) -> &'static str {
        match self {
            Lens::A2a { transport } => transport,
            Lens::Mcp => "jsonrpc",
        }
    }
}

/// What is recorded about a call whose body the gateway never read.
///
/// A body over the cap is not buffered, so nothing in it is known: not the tool, not the
/// argument names, not a fingerprint of the arguments. The receipt therefore says only
/// what was actually observed, which is that a send arrived, that it was too large to
/// read, that no rule was evaluated for it, and whether it was refused or forwarded. The
/// tool is `unknown` because that is the truth; guessing it from the header the body is
/// supposed to mirror is exactly the mistake this gateway refuses to make elsewhere.
///
/// Without this, the one call nobody can account for afterwards is the one a caller
/// padded on purpose.
fn unread(
    state: &Arc<State>,
    parts: &hyper::http::request::Parts,
    wire: &str,
    refused: bool,
) -> Observation {
    let mut resource = serde_json::Map::new();
    resource.insert("estate".into(), json!(state.settings.estate));
    resource.insert("server".into(), json!(state.address));

    let mut action = serde_json::Map::new();
    action.insert("transport".into(), json!("http"));
    action.insert("tool".into(), json!("unknown"));
    action.insert("resource".into(), Value::Object(resource));
    // Extension members, preserved and signed like any other. They say why the rest of
    // an ordinary action is missing, so a reader is never left to guess at a gap.
    action.insert("body_read".into(), json!(false));
    action.insert("wire".into(), json!(wire));

    let agent = match caller(&state.settings, &parts.headers) {
        Some(caller) => {
            let name = caller
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unidentified");
            json!({ "id": format!("mcp-client:{name}"), "name": name, "runtime": "mcp/http" })
        }
        None => json!({ "id": "mcp-client:unidentified", "runtime": "mcp/http" }),
    };

    let observed = Observed {
        action: Value::Object(action),
        principal: principal(&state.settings, &parts.headers),
        agent,
        invocation: json!({
            "chain": [{ "hop": 0, "actor": "mcp-client:unidentified" }],
            "trigger": "tool_call",
            "session_id": header(&parts.headers, mcp::SESSION_HEADER)
                .unwrap_or(&state.settings.run_id)
                .to_string(),
        }),
        // A refusal is a failure, because this gateway is what failed the call. A call
        // that was forwarded is NOT: it went to the agent and nobody here watched how it
        // went, and the format's word for that is `unknown`. Writing `failed` for a call
        // that may well have succeeded would be as much an invention as guessing the
        // tool.
        outcome: if refused {
            json!({
                "status": "failed",
                "error_class": "policy",
                "code": "refused_body_above_cap",
                "latency_ms": 0,
            })
        } else {
            json!({
                "status": "unknown",
                "code": "forwarded_body_above_cap",
            })
        },
        replayed: false,
        owner: None,
    };

    let (bundle_id, bundle_digest, bundle_version) = state
        .hooks
        .bundle()
        .unwrap_or_else(|| (String::new(), String::new(), String::new()));
    let decision = Decision {
        decision: "not_evaluated".into(),
        reason: Some(
            if refused {
                "the body was larger than this gateway reads, so no rule saw it, and the \
                 configuration says fail closed"
            } else {
                "the body was larger than this gateway reads, so no rule saw it, and the \
                 configuration says fail open"
            }
            .into(),
        ),
        bundle_id,
        bundle_digest,
        bundle_version,
        matched: Vec::new(),
        engine: "none".into(),
        evaluated_in_us: 0,
        obligations: Vec::new(),
    };

    Observation {
        observed,
        decision: Some(decision),
    }
}

/// An app calling a tool through a web address.
///
/// The operation is read from the body and never from the header that mirrors it. A
/// server is required to check that the two agree, but an intermediary is not, and a
/// record built from a header that disagreed with the body would name the wrong tool.
fn tool_call(
    state: &Arc<State>,
    parts: &hyper::http::request::Parts,
    parsed: Option<&Value>,
) -> Plan {
    let (tool, request) = match mcp::classify(parsed) {
        mcp::Call::ToolCall { tool, request } => (tool, request),
        mcp::Call::Learn => return Plan::Learn(parsed.cloned().unwrap_or(Value::Null)),
        mcp::Call::Other(reason) => return Plan::Pass(reason),
    };
    let context = state.learned.read().expect("learned lock").context_for(
        &tool,
        &request,
        header(&parts.headers, mcp::PROTOCOL_HEADER),
        header(&parts.headers, mcp::SESSION_HEADER),
        caller(&state.settings, &parts.headers),
        principal(&state.settings, &parts.headers),
        state.settings.estate.clone(),
        state.settings.selectors.clone(),
        &state.address,
        &state.settings.run_id,
    );
    match mcp::observe(&context, &request) {
        Ok(observed) => Plan::Record {
            observed,
            lens: Lens::Mcp,
        },
        Err(e) => {
            state
                .hooks
                .note(&format!("a tool call was not understood: {e}"));
            Plan::Pass("a tool call that was not understood")
        }
    }
}

/// One agent handing work to another.
fn handover(
    state: &Arc<State>,
    parts: &hyper::http::request::Parts,
    path_and_query: &str,
    parsed: Option<&Value>,
) -> Plan {
    let (method, transport, params) =
        match binding::classify(parts.method.as_str(), path_and_query, parsed) {
            Call::Send {
                method,
                transport,
                params,
            } => (method, transport, params),
            Call::Other(reason) => return Plan::Pass(reason),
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
    match a2a::observe(&context, &pair) {
        Ok(observed) => Plan::Record {
            observed,
            lens: Lens::A2a { transport },
        },
        Err(e) => {
            state.hooks.note(&format!("a send was not understood: {e}"));
            Plan::Pass("a send that was not understood")
        }
    }
}

/// An observation waiting for the answer that finishes it.
struct Pending {
    observed: Observed,
    decision: Option<Decision>,
    lens: Lens,
}

/// What is to be done with the answer when it arrives.
// Even up by boxing: no. See `Plan` above.
#[allow(clippy::large_enum_variant)]
enum Follow {
    /// Finish this observation.
    Record(Pending),
    /// Read what the server said about itself. Nothing is recorded.
    Learn(Value),
}

impl Follow {
    fn pending(self) -> Option<Pending> {
        match self {
            Follow::Record(pending) => Some(pending),
            Follow::Learn(_) => None,
        }
    }
}

async fn forward(
    state: &Arc<State>,
    parts: hyper::http::request::Parts,
    path_and_query: String,
    body: Body,
    follow: Option<Follow>,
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
        Ok(Err(e)) => {
            let pending = follow.and_then(Follow::pending);
            return Ok(unreachable(state, pending, started, &e.to_string()));
        }
        Err(_) => {
            let pending = follow.and_then(Follow::pending);
            return Ok(unreachable(
                state,
                pending,
                started,
                "the system being called did not answer within the timeout",
            ));
        }
    };

    let (head, body) = response.into_parts();
    let Some(follow) = follow else {
        return Ok(rebuild(head, body.boxed()));
    };
    let streamed = is_event_stream(&head);
    let cap = state.settings.max_body_bytes;

    match follow {
        Follow::Learn(request) => {
            // The session the server assigned, in the revisions that assigned one. It
            // arrives with the answer to the handshake and is on every request after it.
            let session = header(&head.headers, mcp::SESSION_HEADER).map(str::to_string);
            if streamed {
                let tail = Learning {
                    answer: mcp::Answer::default(),
                    request,
                    session,
                    learned: Arc::clone(&state.learned),
                    hooks: Arc::clone(&state.hooks),
                    done: false,
                };
                return Ok(rebuild(head, BodyExt::boxed(Tapped::new(body, tail))));
            }
            match read_capped(body, cap).await? {
                Read::Buffered(bytes) => {
                    let answer = serde_json::from_slice::<Value>(&bytes).ok();
                    learn(
                        &state.learned,
                        state.hooks.as_ref(),
                        &request,
                        answer.as_ref(),
                        session.as_deref(),
                    );
                    Ok(rebuild(head, full(bytes)))
                }
                // A list of tools larger than the cap is forwarded whole and not read,
                // for the same reason a request body above the cap is: a component in
                // somebody else's path does not grow to fit what it is handed.
                Read::Oversize { prefix, rest } => {
                    state.hooks.note(
                        "this server's answer about itself is larger than --max-body-bytes, \
                         so it was forwarded unread. Calls to its tools carry no digest.",
                    );
                    Ok(rebuild(head, chained(prefix, rest)))
                }
            }
        }
        Follow::Record(pending) => {
            // A streamed answer is handed back frame by frame and read in passing.
            // Holding it until the work finished would turn a stream into a wait, which
            // is the one thing a component in the path must never do to what it watches.
            if streamed {
                let finish = Finish {
                    hooks: Arc::clone(&state.hooks),
                    counters: Arc::clone(&state.counters),
                    observed: pending.observed,
                    decision: pending.decision,
                    started,
                };
                return Ok(match pending.lens {
                    Lens::Mcp => rebuild(
                        head,
                        BodyExt::boxed(Tapped::new(
                            body,
                            Record::new(mcp::Watcher::default(), finish),
                        )),
                    ),
                    Lens::A2a { .. } => rebuild(
                        head,
                        BodyExt::boxed(Tapped::new(
                            body,
                            Record::new(sse::Watcher::default(), finish),
                        )),
                    ),
                });
            }

            let latency = || started.elapsed().as_millis() as u64;
            match read_capped(body, cap).await? {
                Read::Buffered(bytes) => {
                    let answer = answer_value(pending.lens.wire(), head.status, &bytes);
                    let mut observed = pending.observed;
                    match pending.lens {
                        Lens::Mcp => mcp::answered(&mut observed, answer.as_ref(), latency()),
                        Lens::A2a { .. } => a2a::answered(
                            &mut observed,
                            &a2a::Pair {
                                request: &Value::Null,
                                response: answer.as_ref(),
                                latency_ms: Some(latency()),
                            },
                        ),
                    }
                    state.hooks.record(Observation {
                        observed,
                        decision: pending.decision,
                    });
                    state.counters.observed.fetch_add(1, Ordering::Relaxed);
                    Ok(rebuild(head, full(bytes)))
                }
                // The call was made and answered, and the answer was too large to read.
                // A tool that returns a file is ordinary, so this is recorded as a call
                // whose ending nobody read rather than as a failure.
                Read::Oversize { prefix, rest } => {
                    let mut observed = pending.observed;
                    observed.outcome = json!({
                        "status": "unknown",
                        "error_class": "answer_above_cap",
                        "latency_ms": latency(),
                    });
                    state.hooks.record(Observation {
                        observed,
                        decision: pending.decision,
                    });
                    state.counters.observed.fetch_add(1, Ordering::Relaxed);
                    state.counters.above_cap.fetch_add(1, Ordering::Relaxed);
                    Ok(rebuild(head, chained(prefix, rest)))
                }
            }
        }
    }
}

/// Takes in what a server said about itself, and says out loud anything the operator
/// should know. A changed tool definition is the one thing here worth a line.
fn learn(
    learned: &mcp::Shared,
    hooks: &dyn Hooks,
    request: &Value,
    answer: Option<&Value>,
    session: Option<&str>,
) {
    let note = learned
        .write()
        .expect("learned lock")
        .learn(request, answer, session);
    if let Some(note) = note {
        hooks.note(&note);
    }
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
    // The one thing that caused this refusal, named for what it is: a rule for a policy
    // deny, a plan for a revocation. A reader quoting this is quoting evidence, so the
    // key has to say which of the two it is holding.
    cause: Option<(&'static str, String)>,
) -> Response<Body> {
    let mut metadata = serde_json::Map::new();
    if let Some((key, value)) = cause {
        metadata.insert(key.into(), json!(value));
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
/// A body above the cap is not understood, because the gateway will not hold what it has
/// not read, and the fail mode then decides whether the call is refused or forwarded.
/// Either way it is recorded, holding only what was seen: see `unread`. The alternative,
/// reading whatever arrives, is how a component beside somebody else's agent grows
/// without a ceiling.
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

/// Something that reads a streamed answer as it passes and acts once, at the end.
trait Tail: Send + Unpin + 'static {
    fn push(&mut self, data: &[u8]);
    /// The stream ended, or the caller hung up before it did. Both are endings, and the
    /// second is recorded as what it is. Called exactly once.
    fn finish(&mut self);
}

/// What a streamed answer says about how the call went. The two protocols stream
/// different things, so each reads its own, and both leave the forwarding untouched.
trait Watch: Send + Unpin + 'static {
    fn push(&mut self, data: &[u8]);
    fn fill(&self, observed: &mut Observed, latency_ms: u64);
}

impl Watch for sse::Watcher {
    fn push(&mut self, data: &[u8]) {
        sse::Watcher::push(self, data);
    }

    fn fill(&self, observed: &mut Observed, latency_ms: u64) {
        observed.outcome = self.outcome(latency_ms);
        // A fresh delegation carries neither id in the request, because the called agent
        // assigns both, and the stream is where they first appear. Without them the
        // receipts of a longer delegation cannot be joined into one chain.
        if let Some(task_id) = self.task_id() {
            a2a::note(observed, "task_id", task_id);
        }
        if let Some(context_id) = self.context_id() {
            a2a::note(observed, "session_id", context_id);
        }
    }
}

impl Watch for mcp::Watcher {
    fn push(&mut self, data: &[u8]) {
        mcp::Watcher::push(self, data);
    }

    fn fill(&self, observed: &mut Observed, latency_ms: u64) {
        observed.outcome = self.outcome(latency_ms);
    }
}

/// A streamed answer to a call a receipt is owed for.
struct Record<W: Watch> {
    watcher: W,
    finish: Option<Finish>,
}

impl<W: Watch> Record<W> {
    fn new(watcher: W, finish: Finish) -> Self {
        Self {
            watcher,
            finish: Some(finish),
        }
    }
}

impl<W: Watch> Tail for Record<W> {
    fn push(&mut self, data: &[u8]) {
        self.watcher.push(data);
    }

    fn finish(&mut self) {
        let Some(finish) = self.finish.take() else {
            return;
        };
        let mut observed = finish.observed;
        self.watcher
            .fill(&mut observed, finish.started.elapsed().as_millis() as u64);
        finish.hooks.record(Observation {
            observed,
            decision: finish.decision,
        });
        finish.counters.observed.fetch_add(1, Ordering::Relaxed);
    }
}

/// A streamed answer that says what the server is and what it offers.
struct Learning {
    answer: mcp::Answer,
    request: Value,
    session: Option<String>,
    learned: mcp::Shared,
    hooks: Arc<dyn Hooks>,
    done: bool,
}

impl Tail for Learning {
    fn push(&mut self, data: &[u8]) {
        self.answer.push(data);
    }

    fn finish(&mut self) {
        if self.done {
            return;
        }
        self.done = true;
        let answer = self.answer.take();
        learn(
            &self.learned,
            self.hooks.as_ref(),
            &self.request,
            answer.as_ref(),
            self.session.as_deref(),
        );
    }
}

/// A streamed answer on its way back to the caller, read as it passes.
struct Tapped<T: Tail> {
    inner: Incoming,
    tail: T,
}

impl<T: Tail> Tapped<T> {
    fn new(inner: Incoming, tail: T) -> Self {
        Self { inner, tail }
    }
}

impl<T: Tail> hyper::body::Body for Tapped<T> {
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
                    this.tail.push(data);
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(e))) => {
                this.tail.finish();
                Poll::Ready(Some(Err(e)))
            }
            Poll::Ready(None) => {
                this.tail.finish();
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl<T: Tail> Drop for Tapped<T> {
    fn drop(&mut self) {
        self.tail.finish();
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
            run_id: "ses_test".into(),
            principal: json!({ "type": "system" }),
            principal_header: Some("X-Provaneo-Principal".into()),
            caller_header: Some("X-Provaneo-Agent".into()),
            caller_name: None,
            enforce: false,
            fail_closed: false,
            max_body_bytes: 1024,
            upstream_timeout_ms: 1000,
            card_refresh_secs: 0,
            selectors: Vec::new(),
            revocations: Arc::new(crate::revocations::Revocations::default()),
            admin: None,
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
