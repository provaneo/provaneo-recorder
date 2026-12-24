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
                kept.lock().expect("bodies").push(body);
                let _ = stream.write_all(answer.bytes().as_bytes());
                let _ = stream.flush();
            });
        }
    });
    Agent { requests, bodies }
}

#[derive(Clone)]
enum Answer {
    Json(&'static str),
    /// Server-Sent Events, closed by the connection ending, as A2A's streaming does.
    Stream(Vec<&'static str>),
}

impl Answer {
    fn bytes(&self) -> String {
        match self {
            Answer::Json(body) => format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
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
