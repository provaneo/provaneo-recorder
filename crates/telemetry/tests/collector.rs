//! The span sender against a stand-in collector, because the awkward cases are what this
//! has to get right: a collector that answers, one that refuses, and one that is not
//! there at all.

use recorder_telemetry::spans::{payload, send, Span, Traces};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

fn span(n: u64) -> Span {
    Span {
        trace_id: format!("{n:032x}"),
        span_id: format!("{n:016x}"),
        name: "write_file".into(),
        started_unix_nanos: 1_766_000_000_000_000_000,
        duration_nanos: 7_000_000,
        tool: "write_file".into(),
        protocol: "mcp/2026-07-28".into(),
        estate: "example-files".into(),
        outcome: "succeeded".into(),
        decision: Some("not_evaluated".into()),
        receipt_id: format!("01MAM179KQ26C6XR21PMKQ3FH{n}"),
        sequence: n,
        ok: true,
    }
}

/// Answers `answer` to every request and hands back what it was sent.
fn stand_in(answer: &'static str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = listener.local_addr().expect("address").port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = tx.send(whole_request(&mut stream));
            let _ = stream.write_all(answer.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/v1/traces"), rx)
}

/// Reads one whole request, headers and body. Reading once is a flake waiting to happen:
/// the headers and the body can arrive in separate packets, and the test then asserts on
/// a request whose body has not turned up yet.
fn whole_request(stream: &mut std::net::TcpStream) -> String {
    let mut raw: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        raw.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&raw).to_string();
        let Some(headers_end) = text.find("\r\n\r\n") else {
            continue;
        };
        let length: usize = text[..headers_end]
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                match name.eq_ignore_ascii_case("content-length") {
                    true => value.trim().parse().ok(),
                    false => None,
                }
            })
            .unwrap_or(0);
        if raw.len() >= headers_end + 4 + length {
            break;
        }
    }
    String::from_utf8_lossy(&raw).to_string()
}

#[test]
fn a_batch_reaches_the_collector_with_the_token_and_the_spans() {
    let (endpoint, received) =
        stand_in("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
    let dir = std::env::temp_dir().join(format!("provaneo-traces-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let token = dir.join("collector.token");
    std::fs::write(&token, "a-collector-token\n").expect("token written");

    let (traces, _handle) = Traces::start(
        endpoint,
        Some(token),
        2_000,
        "provaneo-recorder".into(),
        "0.1.6".into(),
    );
    traces.push(span(1));
    traces.push(span(2));

    let request = received
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the collector was called");
    assert!(request.starts_with("POST /v1/traces"), "{request}");
    assert!(
        request
            .to_lowercase()
            .contains("content-type: application/json"),
        "{request}"
    );
    // Trimmed, because a token file written by an editor ends in a newline, and a header
    // with a newline in it is a broken request rather than a refused one.
    assert!(
        request
            .to_lowercase()
            .contains("authorization: bearer a-collector-token\r\n"),
        "{request}"
    );
    assert!(request.contains("resourceSpans"), "{request}");
    assert!(request.contains("01MAM179KQ26C6XR21PMKQ3FH1"), "{request}");
    assert_eq!(traces.lost(), 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_collector_that_refuses_is_reported_and_costs_the_record_nothing() {
    let (endpoint, _received) = stand_in(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    );
    let body = payload("provaneo-recorder", "0.1.6", &[span(1)]);
    let answer = send(&endpoint, None, 2_000, &body);
    assert!(answer.is_err(), "a 503 is not a delivery");
    assert!(answer.unwrap_err().contains("503"));
}

#[test]
fn a_collector_that_is_not_there_is_reported_rather_than_waited_on() {
    // Port 1 on loopback refuses at once on every system this runs on.
    let body = payload("provaneo-recorder", "0.1.6", &[span(1)]);
    let started = std::time::Instant::now();
    let answer = send("http://127.0.0.1:1/v1/traces", None, 2_000, &body);
    assert!(answer.is_err());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "a dead collector must not hold anything up"
    );
}
