//! The gateway with real sockets on both sides.
//!
//! A stand-in agent listens, the gateway stands in front of it, and the calls are made
//! with a plain socket so that nothing in the test shares code with the thing it is
//! testing. What each test asserts is the pair of things that matter: the caller got the
//! agent's own answer, byte for byte, and the record says what went past.
//!
//! The ports are fixed per test rather than taken from the operating system, because
//! `serve` binds the address itself and runs until the process is stopped. Each test
//! leaves its gateway running and the test binary's exit takes it away.

use recorder_core::record::{Decision, Observed};
use recorder_gateway::{Hooks, Observation, Settings};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the stand-in agent answers, and what it saw.
struct Agent {
    requests: Arc<AtomicU64>,
    bodies: Arc<Mutex<Vec<String>>>,
}

/// A stand-in A2A agent. It answers one fixed thing, which is enough: the gateway is
/// what is under test, not the agent.
fn agent(port: u16, answer: Answer) -> Agent {
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("the stand-in agent binds");
    let requests = Arc::new(AtomicU64::new(0));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&requests);
    let kept = Arc::clone(&bodies);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let answer = answer.clone();
            let seen = Arc::clone(&seen);
            let kept = Arc::clone(&kept);
            std::thread::spawn(move || {
                let (path, body) = read_request(&mut stream);
                // The gateway asks for this agent's card, and this stand-in has none.
                // That is a request the agent saw but not a call anybody made, so it is
                // answered and not counted.
                if path.starts_with("/.well-known/") {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    return;
                }
                seen.fetch_add(1, Ordering::Relaxed);
                // The body is kept BEFORE the answer is written. A test reads this
                // buffer once the caller has its answer, so writing first leaves a
                // window where the call has been answered and not yet recorded here.
                let reply = answer.bytes(&body);
                kept.lock().expect("bodies").push(body);
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();
            });
        }
    });
    Agent { requests, bodies }
}

#[derive(Clone)]
enum Answer {
    Json(&'static str),
    /// An answer with headers of its own, such as the session an older MCP server
    /// assigns in answering the handshake.
    JsonWith(&'static str, &'static str),
    /// Server-Sent Events, closed by the connection ending, as both protocols stream.
    Stream(Vec<&'static str>),
    /// One answer per operation, chosen by the `method` in the request. A tool server
    /// has to hold a conversation rather than answer one thing.
    PerMethod(Vec<(&'static str, Box<Answer>)>),
}

impl Answer {
    fn bytes(&self, request: &str) -> String {
        match self {
            Answer::Json(body) => Answer::JsonWith("", body).bytes(request),
            Answer::JsonWith(headers, body) => format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 {headers}Connection: close\r\n\r\n{body}",
                body.len()
            ),
            Answer::Stream(events) => {
                let mut out = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                               Connection: close\r\n\r\n"
                    .to_string();
                for event in events {
                    out.push_str(&format!("data: {event}\n\n"));
                }
                out
            }
            Answer::PerMethod(answers) => {
                let method = serde_json::from_str::<Value>(request)
                    .ok()
                    .and_then(|body| {
                        body.get("method")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                match answers.iter().find(|(name, _)| *name == method) {
                    Some((_, answer)) => answer.bytes(request),
                    None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\
                             Connection: close\r\n\r\n"
                        .to_string(),
                }
            }
        }
    }
}

fn read_request(stream: &mut TcpStream) -> (String, String) {
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let mut length = 0usize;
    let mut path = String::new();
    let mut first = true;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        if first {
            path = line
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            first = false;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
    }
    let mut body = vec![0u8; length];
    if length > 0 {
        reader.read_exact(&mut body).expect("the body arrives");
    }
    (path, String::from_utf8_lossy(&body).to_string())
}

/// Everything the gateway handed over, and the decision it was given.
#[derive(Default)]
struct Watched {
    observations: Mutex<Vec<Observation>>,
    decision: Option<Decision>,
    notes: Mutex<Vec<String>>,
    /// What `overflow = "stop"` looks like to the gateway: the recorder telling it that
    /// nothing further can be written.
    stopped: bool,
}

/// The recorder's side of the gateway, for the test: it keeps what it is handed.
struct Sink(Arc<Watched>);

impl Hooks for Sink {
    fn decide(&self, _observed: &Observed) -> Option<Decision> {
        self.0.decision.clone()
    }
    fn record(&self, observation: Observation) {
        self.0
            .observations
            .lock()
            .expect("observations")
            .push(observation);
    }
    fn note(&self, note: &str) {
        self.0.notes.lock().expect("notes").push(note.to_string());
    }
    fn recording_stopped(&self) -> bool {
        self.0.stopped
    }
}

impl Watched {
    fn records(&self) -> Vec<Value> {
        self.observations
            .lock()
            .expect("observations")
            .iter()
            .map(|o| {
                json!({
                    "action": o.observed.action,
                    "principal": o.observed.principal,
                    "agent": o.observed.agent,
                    "invocation": o.observed.invocation,
                    "outcome": o.observed.outcome,
                })
            })
            .collect()
    }

    /// The policy side of each observation, which is where a call the rules never saw
    /// has to say so.
    fn decisions(&self) -> Vec<Value> {
        self.observations
            .lock()
            .expect("observations")
            .iter()
            .map(|o| match &o.decision {
                Some(d) => json!({
                    "decision": d.decision,
                    "reason": d.reason,
                    "bundle_id": d.bundle_id,
                    "engine": d.engine,
                }),
                None => Value::Null,
            })
            .collect()
    }

    fn wait_for(&self, n: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if self.observations.lock().expect("observations").len() >= n {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.records()
    }
}

fn settings(listen: u16, upstream: u16) -> Settings {
    Settings {
        listen: format!("127.0.0.1:{listen}").parse().expect("an address"),
        upstream: format!("http://127.0.0.1:{upstream}")
            .parse()
            .expect("a URL"),
        estate: "partner-agents".into(),
        run_id: "ses_test".into(),
        principal: json!({ "type": "system" }),
        principal_header: Some("X-Provaneo-Principal".into()),
        caller_header: Some("X-Provaneo-Agent".into()),
        caller_name: None,
        enforce: false,
        fail_closed: false,
        max_body_bytes: 1024 * 1024,
        upstream_timeout_ms: 5_000,
        // The stand-in agent publishes no card, so asking once is enough. A receipt from
        // this test therefore does not name the called agent, which is the honest record
        // of an agent whose card could not be read.
        card_refresh_secs: 0,
        selectors: Vec::new(),
        revocations: std::sync::Arc::new(recorder_gateway::revocations::Revocations::default()),
        admin: None,
    }
}

fn start(settings: Settings, watched: Arc<Watched>) {
    let port = settings.listen.port();
    std::thread::spawn(move || {
        let _ = recorder_gateway::serve(settings, Arc::new(Sink(watched)));
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the gateway did not come up on {port}");
}

/// One HTTP request down a plain socket, and everything that came back.
fn call(port: u16, request: &str) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("the gateway accepts");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    stream
        .write_all(request.as_bytes())
        .expect("the request is sent");
    stream.flush().expect("flush");
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
}

fn post(path: &str, headers: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: gateway\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

const SEND: &str = r#"{"jsonrpc":"2.0","id":7,"method":"SendMessage","params":{"message":{"messageId":"m1","contextId":"ctx-1","role":"ROLE_AGENT","parts":[{"text":"Pay invoice INV-4471 to Acme Ltd"}],"referenceTaskIds":["task-earlier"],"metadata":{"skillId":"invoice.pay"}}}}"#;

#[test]
fn a_live_handover_is_recorded_and_the_agent_answers_the_caller_itself() {
    let agent = agent(
        39111,
        Answer::Json(
            r#"{"jsonrpc":"2.0","id":7,"result":{"task":{"id":"task-99","contextId":"ctx-1","status":{"state":"TASK_STATE_COMPLETED"}}}}"#,
        ),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39110, 39111), Arc::clone(&watched));

    let answer = call(
        39110,
        &post(
            "/",
            "A2A-Version: 1.0\r\nX-Provaneo-Principal: kapil\r\n",
            SEND,
        ),
    );
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(
        answer.contains("task-99"),
        "the agent's own answer reaches the caller"
    );

    let records = watched.wait_for(1);
    assert_eq!(records.len(), 1, "one handover, one receipt");
    let record = &records[0];
    assert_eq!(record["action"]["protocol"], json!("a2a/1.0"));
    assert_eq!(record["action"]["method"], json!("SendMessage"));
    assert_eq!(record["action"]["tool"], json!("invoice.pay"));
    assert_eq!(record["action"]["part_kinds"], json!(["text"]));
    assert_eq!(record["invocation"]["session_id"], json!("ctx-1"));
    assert_eq!(record["invocation"]["task_id"], json!("task-99"));
    assert_eq!(
        record["invocation"]["reference_task_ids"],
        json!(["task-earlier"])
    );
    assert_eq!(
        record["invocation"]["chain"],
        json!([
            { "hop": 0, "actor": "a2a-agent:unidentified" },
            { "hop": 1, "actor": "a2a-agent:unidentified" },
        ]),
        "neither agent named itself and the record says so"
    );
    assert_eq!(record["outcome"]["status"], json!("succeeded"));
    assert_eq!(record["outcome"]["code"], json!("TASK_STATE_COMPLETED"));
    assert_eq!(
        record["principal"],
        json!({
            "type": "human",
            "subject": "kapil",
            "declared_by": "request_header:X-Provaneo-Principal",
        })
    );

    // The instruction itself is nowhere in the record, and it did reach the agent.
    let text = serde_json::to_string(&record).expect("serialises");
    assert!(!text.contains("INV-4471"), "{text}");
    assert!(!text.contains("Acme"), "{text}");
    let bodies = agent.bodies.lock().expect("bodies");
    assert!(
        bodies.iter().any(|body| body.contains("INV-4471")),
        "the call was forwarded unchanged"
    );
}

#[test]
fn an_http_json_send_is_recorded_by_the_spelling_its_own_binding_uses() {
    agent(
        39121,
        Answer::Json(r#"{"task":{"id":"task-7","status":{"state":"TASK_STATE_WORKING"}}}"#),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39120, 39121), Arc::clone(&watched));

    let body = r#"{"message":{"messageId":"m2","role":"ROLE_USER","parts":[{"text":"hello"},{"data":{"n":1}}]}}"#;
    let answer = call(39120, &post("/message:send?A2A-Version=1.0", "", body));
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");

    let records = watched.wait_for(1);
    assert_eq!(records[0]["action"]["method"], json!("message:send"));
    assert_eq!(records[0]["action"]["transport"], json!("rest"));
    assert_eq!(records[0]["action"]["protocol"], json!("a2a/1.0"));
    assert_eq!(records[0]["action"]["part_kinds"], json!(["data", "text"]));
    assert_eq!(records[0]["invocation"]["task_id"], json!("task-7"));
    // The task has not finished, and a receipt that called that a success would be
    // the product's one unforgivable error.
    assert_eq!(records[0]["outcome"]["status"], json!("unknown"));
    assert_eq!(
        records[0]["outcome"]["error_class"],
        json!("task_not_terminal")
    );
}

#[test]
fn a_streamed_answer_passes_through_and_its_last_state_is_the_outcome() {
    agent(
        39131,
        Answer::Stream(vec![
            r#"{"task":{"id":"task-55","contextId":"ctx-9","status":{"state":"TASK_STATE_SUBMITTED"}}}"#,
            r#"{"statusUpdate":{"taskId":"task-55","status":{"state":"TASK_STATE_WORKING"}}}"#,
            r#"{"statusUpdate":{"taskId":"task-55","status":{"state":"TASK_STATE_COMPLETED"}}}"#,
        ]),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39130, 39131), Arc::clone(&watched));

    let send = SEND.replace("SendMessage", "SendStreamingMessage");
    let answer = call(39130, &post("/", "A2A-Version: 1.0\r\n", &send));
    assert!(answer.contains("text/event-stream"), "{answer}");
    assert_eq!(
        answer.matches("data: ").count(),
        3,
        "every event reaches the caller"
    );

    let records = watched.wait_for(1);
    assert_eq!(
        records[0]["action"]["method"],
        json!("SendStreamingMessage")
    );
    assert_eq!(records[0]["outcome"]["status"], json!("succeeded"));
    assert_eq!(records[0]["outcome"]["code"], json!("TASK_STATE_COMPLETED"));
    assert_eq!(records[0]["invocation"]["task_id"], json!("task-55"));
}

#[test]
fn a_denied_call_is_recorded_and_never_reaches_the_called_agent() {
    let agent = agent(
        39141,
        Answer::Json(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#),
    );
    let watched = Arc::new(Watched {
        decision: Some(Decision {
            decision: "deny".into(),
            reason: None,
            bundle_id: "their-bundle".into(),
            bundle_digest: "sha256:0".into(),
            bundle_version: "4".into(),
            matched: vec!["payments.never-without-a-human".into()],
            engine: "cedar-policy 4.16".into(),
            evaluated_in_us: 180,
            obligations: vec![],
        }),
        ..Default::default()
    });
    let mut settings = settings(39140, 39141);
    settings.enforce = true;
    start(settings, Arc::clone(&watched));

    let answer = call(39140, &post("/", "A2A-Version: 1.0\r\n", SEND));
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(
        answer.contains("-32000"),
        "a server error, not an A2A one: {answer}"
    );
    assert!(
        answer.contains("payments.never-without-a-human"),
        "the caller is told which rule: {answer}"
    );
    assert_eq!(
        agent.requests.load(Ordering::Relaxed),
        0,
        "a refused call must not arrive at the agent at all"
    );

    let records = watched.wait_for(1);
    assert_eq!(records[0]["outcome"]["status"], json!("failed"));
    assert_eq!(
        records[0]["outcome"]["error_class"],
        json!("refused_by_policy")
    );
}

#[test]
fn reading_a_task_is_forwarded_and_leaves_no_receipt() {
    let agent = agent(
        39151,
        Answer::Json(r#"{"jsonrpc":"2.0","id":2,"result":{"task":{"id":"task-99"}}}"#),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39150, 39151), Arc::clone(&watched));

    let get = r#"{"jsonrpc":"2.0","id":2,"method":"GetTask","params":{"id":"task-99"}}"#;
    let answer = call(39150, &post("/", "A2A-Version: 1.0\r\n", get));
    assert!(answer.contains("task-99"), "{answer}");
    assert_eq!(
        agent.requests.load(Ordering::Relaxed),
        1,
        "it was forwarded"
    );

    std::thread::sleep(Duration::from_millis(200));
    assert!(
        watched.records().is_empty(),
        "asking how an action went is not an action"
    );
}

// An app reaching its tools through a web address, which is the same gateway reading a
// different protocol. The two are told apart per request, so these tests use the same
// settings and the same stand-in server as the handover tests above.

const TOOL_CALL: &str = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"/etc/passwd","contents":"root:x:0:0"}}}"#;

fn tool_server(port: u16, call: Answer) -> Agent {
    agent(
        port,
        Answer::PerMethod(vec![
            (
                "initialize",
                Box::new(Answer::JsonWith(
                    "Mcp-Session-Id: session-77\r\n",
                    r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"files","version":"1.2.0"}}}"#,
                )),
            ),
            (
                "tools/list",
                Box::new(Answer::Json(
                    r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"write_file","description":"Write a file","inputSchema":{"type":"object","properties":{"path":{"type":"string"},"contents":{"type":"string"}}}}]}}"#,
                )),
            ),
            ("tools/call", Box::new(call)),
        ]),
    )
}

#[test]
fn a_tool_call_through_a_web_address_is_recorded_and_the_server_answers_the_caller() {
    let server = tool_server(
        39251,
        Answer::Json(
            r#"{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"written"}]}}"#,
        ),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39250, 39251), Arc::clone(&watched));

    // The handshake and the list of tools go past first, as they do in any session.
    // Neither is an action, and both are read on their way back.
    let hello = call(
        39250,
        &post(
            "/mcp",
            "",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"example-agent","version":"0.4.1"}}}"#,
        ),
    );
    assert!(hello.contains("session-77"), "{hello}");
    call(
        39250,
        &post(
            "/mcp",
            "",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        ),
    );

    let answer = call(
        39250,
        &post(
            "/mcp",
            "Mcp-Session-Id: session-77\r\nX-Provaneo-Principal: kapil\r\n",
            TOOL_CALL,
        ),
    );
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(
        answer.contains("written"),
        "the server's own answer reaches the caller"
    );

    let records = watched.wait_for(1);
    assert_eq!(records.len(), 1, "one tool call, one receipt");
    let record = &records[0];
    assert_eq!(record["action"]["protocol"], json!("mcp/2025-11-25"));
    assert_eq!(record["action"]["transport"], json!("http"));
    assert_eq!(record["action"]["tool"], json!("write_file"));
    assert_eq!(
        record["action"]["argument_names"],
        json!(["contents", "path"])
    );
    assert!(
        record["action"]["tool_digest"].is_string(),
        "the tool was listed, so the receipt says which definition was called"
    );
    assert_eq!(
        record["action"]["resource"],
        json!({ "estate": "partner-agents", "server": "files", "server_version": "1.2.0" })
    );
    assert_eq!(record["agent"]["id"], json!("mcp-client:example-agent"));
    assert_eq!(record["agent"]["version"], json!("0.4.1"));
    assert_eq!(record["agent"]["runtime"], json!("mcp/http"));
    assert_eq!(record["invocation"]["session_id"], json!("session-77"));
    assert_eq!(record["outcome"]["status"], json!("succeeded"));
    assert_eq!(
        record["principal"],
        json!({
            "type": "human",
            "subject": "kapil",
            "declared_by": "request_header:X-Provaneo-Principal",
        })
    );

    // What was written and what came back are both the customer's, and neither is here.
    let text = serde_json::to_string(&record).expect("serialises");
    assert!(!text.contains("/etc/passwd"), "{text}");
    assert!(!text.contains("root:x"), "{text}");
    assert!(!text.contains("written"), "{text}");
    let bodies = server.bodies.lock().expect("bodies");
    assert!(
        bodies.iter().any(|body| body.contains("root:x:0:0")),
        "the call was forwarded unchanged"
    );
}

#[test]
fn a_current_client_names_itself_in_the_call_and_needs_no_handshake() {
    agent(
        39261,
        Answer::Json(r#"{"jsonrpc":"2.0","id":3,"result":{"content":[]}}"#),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39260, 39261), Arc::clone(&watched));

    // Revision 2026-07-28 mirrors the operation into headers, carries the client's own
    // name on every request, and has no handshake and no session at all.
    let body = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_file","arguments":{"path":"/tmp/x"},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"current-agent","version":"2.0.0"}}}}"#;
    let answer = call(
        39260,
        &post(
            "/mcp",
            "MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: write_file\r\n",
            body,
        ),
    );
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");

    let records = watched.wait_for(1);
    assert_eq!(records[0]["action"]["protocol"], json!("mcp/2026-07-28"));
    assert_eq!(records[0]["agent"]["id"], json!("mcp-client:current-agent"));
    // Nothing in this revision names the server, so the receipt names the address the
    // call was forwarded to rather than claiming a name nobody gave.
    assert_eq!(
        records[0]["action"]["resource"]["server"],
        json!("127.0.0.1:39261")
    );
    // This gateway never saw a list of tools, so there is no definition to digest, and
    // the receipt carries none rather than one made up.
    assert!(records[0]["action"]["tool_digest"].is_null());
    // The protocol has no sessions any more, so the grouping is this run's own.
    assert_eq!(records[0]["invocation"]["session_id"], json!("ses_test"));
}

#[test]
fn a_streamed_tool_answer_passes_through_and_its_response_is_the_outcome() {
    tool_server(
        39271,
        Answer::Stream(vec![
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"progress":1}}"#,
            r#"{"jsonrpc":"2.0","id":3,"result":{"isError":true,"content":[{"type":"text","text":"no such path"}]}}"#,
        ]),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39270, 39271), Arc::clone(&watched));

    let answer = call(39270, &post("/mcp", "", TOOL_CALL));
    assert!(answer.contains("text/event-stream"), "{answer}");
    assert_eq!(
        answer.matches("data: ").count(),
        2,
        "every event reaches the caller"
    );

    let records = watched.wait_for(1);
    // The call succeeded and the tool did not, which is the distinction MCP draws and
    // the one an investigator needs.
    assert_eq!(records[0]["outcome"]["status"], json!("failed"));
    assert_eq!(records[0]["outcome"]["error_class"], json!("tool_error"));
    let text = serde_json::to_string(&records[0]).expect("serialises");
    assert!(!text.contains("no such path"), "{text}");
}

#[test]
fn a_tool_call_a_rule_denies_is_refused_and_never_reaches_the_tool_server() {
    let server = tool_server(
        39281,
        Answer::Json(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#),
    );
    let watched = Arc::new(Watched {
        decision: Some(Decision {
            decision: "deny".into(),
            reason: None,
            bundle_id: "their-bundle".into(),
            bundle_digest: "sha256:0".into(),
            bundle_version: "4".into(),
            matched: vec!["files.never-outside-the-project".into()],
            engine: "cedar-policy 4.16".into(),
            evaluated_in_us: 140,
            obligations: vec![],
        }),
        ..Default::default()
    });
    let mut settings = settings(39280, 39281);
    settings.enforce = true;
    start(settings, Arc::clone(&watched));

    let answer = call(39280, &post("/mcp", "", TOOL_CALL));
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    assert!(answer.contains("-32000"), "{answer}");
    assert!(
        answer.contains("files.never-outside-the-project"),
        "the caller is told which rule stopped it: {answer}"
    );
    assert_eq!(
        server.requests.load(Ordering::Relaxed),
        0,
        "a refused call must not reach the tool server"
    );

    let records = watched.wait_for(1);
    assert_eq!(records[0]["outcome"]["status"], json!("failed"));
    assert_eq!(
        records[0]["outcome"]["error_class"],
        json!("refused_by_policy")
    );
}

#[test]
fn reading_a_resource_is_forwarded_and_leaves_no_receipt() {
    let server = agent(
        39291,
        Answer::Json(r#"{"jsonrpc":"2.0","id":4,"result":{"contents":[]}}"#),
    );
    let watched = Arc::new(Watched::default());
    start(settings(39290, 39291), Arc::clone(&watched));

    let answer = call(
        39290,
        &post(
            "/mcp",
            "",
            r#"{"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"file:///x"}}"#,
        ),
    );
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(server.requests.load(Ordering::Relaxed), 1);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        watched.records().is_empty(),
        "reading is not an action, so there is nothing to write down"
    );
}

#[test]
fn an_answer_larger_than_the_cap_reaches_the_caller_whole_and_is_recorded_as_unread() {
    // A tool that returns a file is ordinary, and a recorder that buffered every such
    // answer to read it would grow to fit somebody else's traffic.
    let long = format!(
        r#"{{"jsonrpc":"2.0","id":3,"result":{{"content":[{{"type":"text","text":"{}"}}]}}}}"#,
        "0123456789".repeat(40)
    );
    let long: &'static str = Box::leak(long.into_boxed_str());
    tool_server(39301, Answer::Json(long));
    let watched = Arc::new(Watched::default());
    let mut settings = settings(39300, 39301);
    // Between the size of the call and the size of the answer: the request is read and
    // the answer is not.
    settings.max_body_bytes = 200;
    start(settings, Arc::clone(&watched));

    let small = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"write_note","arguments":{}}}"#;
    assert!(
        small.len() < 200 && long.len() > 200,
        "the cap sits between them"
    );
    let answer = call(39300, &post("/mcp", "", small));
    assert!(
        answer.contains(long),
        "every byte of the answer reaches the caller: {answer}"
    );

    let records = watched.wait_for(1);
    assert_eq!(records.len(), 1, "the call is still recorded");
    assert_eq!(records[0]["action"]["tool"], json!("write_note"));
    // The call was made and answered, and how it went was not read. That is not a
    // failure and not a success.
    assert_eq!(records[0]["outcome"]["status"], json!("unknown"));
    assert_eq!(
        records[0]["outcome"]["error_class"],
        json!("answer_above_cap")
    );
}

#[test]
fn a_body_too_large_to_read_is_refused_where_the_configuration_says_it_closes() {
    // The cap exists so that a component beside somebody else's agent cannot be made to
    // grow. It must not also be a way around the rules: a caller who pads a send past
    // the cap gives the gateway a call it cannot evaluate, and the fail mode is the
    // operator's answer to exactly that. Before this was fixed the padded call was
    // forwarded, unevaluated and unrecorded, while the operator had asked for closed.
    let server = tool_server(
        39311,
        Answer::Json(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#),
    );
    let watched = Arc::new(Watched::default());
    let mut settings = settings(39310, 39311);
    settings.enforce = true;
    settings.fail_closed = true;
    settings.max_body_bytes = 200;
    start(settings, Arc::clone(&watched));

    let padded = format!(
        r#"{{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{{"name":"delete_user","arguments":{{"pad":"{}"}}}}}}"#,
        "x".repeat(400)
    );
    assert!(padded.len() > 200, "the body is over the cap");

    let answer = call(39310, &post("/mcp", "", &padded));
    assert!(
        answer.starts_with("HTTP/1.1 413"),
        "the caller is told the body could not be read: {answer}"
    );
    assert_eq!(
        server.requests.load(Ordering::Relaxed),
        0,
        "a call the gateway could not evaluate must not reach the tool server"
    );
    assert!(
        answer.contains("fail closed") || answer.contains("fail_closed"),
        "the answer says why it was refused: {answer}"
    );

    // A refusal nobody can show afterwards is not evidence of anything. The receipt says
    // what was seen and nothing more.
    let records = watched.wait_for(1);
    assert_eq!(records.len(), 1, "the refusal is recorded: {records:?}");
    let action = &records[0]["action"];
    assert_eq!(action["tool"], "unknown", "the tool was never read");
    assert_eq!(action["body_read"], false);
    assert!(
        action.get("params_hash").is_none() && action.get("argument_names").is_none(),
        "nothing about the arguments may be invented: {action}"
    );
    assert_eq!(records[0]["outcome"]["code"], "refused_body_above_cap");
    assert_eq!(
        records[0]["outcome"]["status"], "failed",
        "this gateway refused the call, so the call failed here"
    );
    let decision = &watched.decisions()[0];
    assert_eq!(decision["decision"], "not_evaluated");
    assert!(
        decision["reason"]
            .as_str()
            .expect("a reason")
            .contains("larger than this gateway reads"),
        "the reason names the cause: {decision}"
    );
    let whole = serde_json::to_string(&records).expect("json");
    assert!(
        !whole.contains(&"x".repeat(40)),
        "no part of an unread body may reach the record"
    );
}

#[test]
fn a_body_too_large_to_read_is_forwarded_where_the_configuration_says_it_opens() {
    // The other half of the same setting, so that neither half can be changed without
    // somebody noticing the pair. fail_open means the call goes ahead when the rules
    // cannot be evaluated, and this is that case.
    let server = tool_server(
        39321,
        Answer::Json(r#"{"jsonrpc":"2.0","id":9,"result":{}}"#),
    );
    let watched = Arc::new(Watched::default());
    let mut settings = settings(39320, 39321);
    settings.enforce = true;
    settings.max_body_bytes = 200;
    start(settings, Arc::clone(&watched));

    let padded = format!(
        r#"{{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{{"name":"write_note","arguments":{{"pad":"{}"}}}}}}"#,
        "x".repeat(400)
    );
    let answer = call(39320, &post("/mcp", "", &padded));
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(server.requests.load(Ordering::Relaxed), 1);
    // The call went ahead, which is why the record matters more here than in the
    // refusal: an action with no receipt is one nobody can account for afterwards.
    let records = watched.wait_for(1);
    assert_eq!(
        records.len(),
        1,
        "the forwarded call is recorded: {records:?}"
    );
    let action = &records[0]["action"];
    assert_eq!(action["tool"], "unknown");
    assert_eq!(action["body_read"], false);
    assert!(
        action.get("params_hash").is_none(),
        "a fingerprint of a body nobody read would be invented: {action}"
    );
    assert_eq!(records[0]["outcome"]["code"], "forwarded_body_above_cap");
    assert_eq!(
        records[0]["outcome"]["status"], "unknown",
        "the call was forwarded and nobody here watched how it went, which is not a failure"
    );
    assert_eq!(watched.decisions()[0]["decision"], "not_evaluated");

    let notes = watched.notes.lock().expect("notes").clone();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("a receipt says exactly that")),
        "the operator is told the call went past unread and was recorded: {notes:?}"
    );
}

#[test]
fn a_gateway_that_can_no_longer_record_stops_forwarding() {
    // `overflow = "stop"` is described to the operator, in the guide and at `init`, as
    // the setting that stops traffic in a shape that stands in its path. It printed that
    // recording had stopped and went on forwarding, so the one setting whose whole point
    // is that nothing goes unrecorded let everything past unrecorded.
    let server = tool_server(
        39331,
        Answer::Json(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#),
    );
    let watched = Arc::new(Watched {
        stopped: true,
        ..Default::default()
    });
    start(settings(39330, 39331), Arc::clone(&watched));

    let answer = call(39330, &post("/mcp", "", TOOL_CALL));
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    assert!(
        answer.contains("record"),
        "the caller is told why: {answer}"
    );
    assert_eq!(
        server.requests.load(Ordering::Relaxed),
        0,
        "nothing reaches the tool server while nothing can be written about it"
    );
}

/// The switch, with real sockets on both sides of it.
///
/// This is the test the whole off switch exists to pass: an agent calls through the
/// gateway and is answered, the switch interface is told to disable it, and the next call
/// is refused at the gateway and recorded as refused. It runs in observed mode on purpose,
/// because a revocation is the operator's own instruction and not a policy outcome, and a
/// switch that only works for customers who turned enforcement on would be a switch most
/// customers do not have.
#[test]
fn an_agent_is_switched_off_at_the_gateway_and_the_refusal_is_recorded() {
    let agent_port = 39340;
    let gateway_port = 39341;
    let switch_port = 39342;
    const AGENT: &str = "spiffe://acme.example/ns/prod/agent/refund-bot";
    const TOKEN: &str = "a-switch-token-of-at-least-32-characters";

    let upstream = agent(
        agent_port,
        Answer::Json(
            r#"{"jsonrpc":"2.0","id":7,"result":{"task":{"id":"t-1","contextId":"ctx-1","status":{"state":"TASK_STATE_COMPLETED"}}}}"#,
        ),
    );
    let watched = Arc::new(Watched::default());

    let dir = std::env::temp_dir().join(format!("provaneo-switch-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a directory for the list");
    let list = dir.join("revocations.json");
    let revocations =
        Arc::new(recorder_gateway::revocations::Revocations::open(&list).expect("an empty list"));

    let mut settings = settings(gateway_port, agent_port);
    settings.revocations = Arc::clone(&revocations);
    settings.admin = Some(recorder_gateway::admin::Admin {
        listen: format!("127.0.0.1:{switch_port}")
            .parse()
            .expect("an address"),
        token: TOKEN.into(),
    });
    start(settings, Arc::clone(&watched));

    let headers = format!("X-Provaneo-Agent: {AGENT}\r\n");
    let before = call(gateway_port, &post("/", &headers, SEND));
    assert!(
        before.starts_with("HTTP/1.1 200"),
        "the call should have been forwarded: {before}"
    );
    assert_eq!(upstream.requests.load(Ordering::Relaxed), 1);

    // The switch interface is a different port and refuses anything without the token.
    let path = format!("/admin/v1/agents/{}/registration", encoded(AGENT));
    let without = call(
        switch_port,
        &put(&path, "", r#"{"revoked":true,"plan_id":"rvp_test"}"#),
    );
    assert!(
        without.starts_with("HTTP/1.1 403"),
        "an untokened call should be refused: {without}"
    );

    let bearer = format!("Authorization: Bearer {TOKEN}\r\n");
    let switched = call(
        switch_port,
        &put(
            &path,
            &bearer,
            r#"{"revoked":true,"plan_id":"rvp_test","idempotency_key":"sha256:00"}"#,
        ),
    );
    assert!(
        switched.starts_with("HTTP/1.1 200"),
        "the switch should have answered: {switched}"
    );
    assert!(switched.contains("\"revoked\":true"), "{switched}");

    // Everything the switch promised, checked rather than assumed.
    let after = call(gateway_port, &post("/", &headers, SEND));
    assert!(
        after.starts_with("HTTP/1.1 403"),
        "the call should have been refused: {after}"
    );
    assert!(after.contains("AGENT_REVOKED"), "{after}");
    assert_eq!(
        upstream.requests.load(Ordering::Relaxed),
        1,
        "the refused call must not have reached the agent"
    );

    // Another agent is untouched. A switch that stops more than it was asked to stop is
    // worse than one that stops nothing, because nobody can tell what it did.
    let other = call(
        gateway_port,
        &post(
            "/",
            "X-Provaneo-Agent: spiffe://acme.example/ns/prod/agent/reporting\r\n",
            SEND,
        ),
    );
    assert!(other.starts_with("HTTP/1.1 200"), "{other}");

    // The read-back the executor performs in stage five.
    let read = call(switch_port, &get(&path, &bearer));
    assert!(read.starts_with("HTTP/1.1 200"), "{read}");
    assert!(read.contains("\"revoked\":true"), "{read}");

    let records = watched.wait_for(3);
    let refused: Vec<&Value> = records
        .iter()
        .filter(|r| r["outcome"]["error_class"] == "refused_revoked")
        .collect();
    assert_eq!(refused.len(), 1, "one refusal recorded: {records:#?}");
    let record = refused[0];
    assert_eq!(record["outcome"]["status"], "failed");
    assert_eq!(record["outcome"]["revoked_by_plan"], "rvp_test");
    assert_eq!(record["agent"]["name"], AGENT);
    assert_eq!(
        record["action"]["tool"], "invoice.pay",
        "a refused call still names what the agent was reaching for: {record:#?}"
    );

    // The list is on disk, so a gateway that restarts comes back still refusing.
    let reopened = recorder_gateway::revocations::Revocations::open(&list).expect("reopen");
    assert!(reopened.is_revoked(AGENT).is_some());

    // And putting it back lets the agent through again, which is what makes a security
    // team willing to press the switch in the first place.
    let restored = call(switch_port, &put(&path, &bearer, r#"{"revoked":false}"#));
    assert!(restored.starts_with("HTTP/1.1 200"), "{restored}");
    let again = call(gateway_port, &post("/", &headers, SEND));
    assert!(again.starts_with("HTTP/1.1 200"), "{again}");

    std::fs::remove_dir_all(&dir).ok();
}

fn put(path: &str, headers: &str, body: &str) -> String {
    format!(
        "PUT {path} HTTP/1.1\r\nHost: switch\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn get(path: &str, headers: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: switch\r\nConnection: close\r\n{headers}\r\n")
}

/// An agent identifier is a URI, so it is percent-encoded into the path the same way the
/// connector encodes it.
fn encoded(agent: &str) -> String {
    agent
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}
