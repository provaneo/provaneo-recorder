//! The recorder watched by the tools a customer already runs: the counters it serves and
//! the spans it sends, driven for real rather than described.
//!
//! Both halves are asserted the same way as every other outbound path in this repository.
//! The counters have to be there, the span has to arrive, and neither may carry anything
//! about what a call was passed. The canary strings are the same ones the argument-value
//! test uses, for the same reason: a match is this call's arguments and not a coincidence.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;

const CANARY_VALUE: &str = "CANARY-7f3a1d-argument-value";
const CANARY_PATH: &str = "/CANARY-7f3a1d/secret-report.csv";

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-watching-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn init(dir: &PathBuf) {
    let out = Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .args(["init", "--tenant", "watching"])
        .arg("--dir")
        .arg(dir)
        .args([
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
            "--for",
            "watching-test",
        ])
        .output()
        .expect("init runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A port nothing else is using. Bound, read, and released, which is the usual race and
/// the usual answer: the recorder binds it a moment later and a test machine is not
/// handing out ports to anybody else in between.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("binds")
        .local_addr()
        .expect("address")
        .port()
}

/// A stand-in collector that hands back the first request it receives.
fn collector() -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = listener.local_addr().expect("address").port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let _ = tx.send(whole_request(&mut stream));
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            let _ = stream.flush();
        }
    });
    (port, rx)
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

fn scrape(port: u16) -> String {
    let mut stream =
        TcpStream::connect(("127.0.0.1", port)).expect("the recorder's endpoint accepts");
    write!(stream, "GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n").expect("writes");
    let mut answer = String::new();
    stream.read_to_string(&mut answer).expect("reads");
    answer
}

#[test]
fn the_counters_and_the_span_describe_the_call_without_carrying_it() {
    let dir = tempdir("endpoint");
    init(&dir);
    let config_path = dir.join("recorder.toml");
    let metrics_port = free_port();
    let (collector_port, received) = collector();

    let mut config = std::fs::read_to_string(&config_path).expect("config reads");
    config.push_str(&format!(
        "\n[telemetry]\nmetrics_addr = \"127.0.0.1:{metrics_port}\"\n\
         otlp_endpoint = \"http://127.0.0.1:{collector_port}/v1/traces\"\ntimeout_ms = 2000\n"
    ));
    std::fs::write(&config_path, config).expect("config written");

    // A tap in front of the example server, driven down its own stdin the way an app
    // drives it. `true` would exit before anything could be scraped.
    let mut tap = Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .arg("tap")
        .arg("--config")
        .arg(&config_path)
        .arg("--")
        .arg("node")
        .arg(
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/mcp-echo-server.mjs")
                .canonicalize()
                .expect("the example server is in the repository"),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // The recorder's own diagnostics are not what this test reads, and a pipe
        // nobody drains can fill and stop the child.
        .stderr(Stdio::null())
        .spawn()
        .expect("the tap starts");

    let mut to_tap = tap.stdin.take().expect("stdin");
    let from_tap = BufReader::new(tap.stdout.take().expect("stdout"));
    let mut lines = from_tap.lines();

    let send = |to_tap: &mut std::process::ChildStdin, message: &str| {
        writeln!(to_tap, "{message}").expect("writes");
        to_tap.flush().expect("flushes");
    };
    send(
        &mut to_tap,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2026-07-28","clientInfo":{"name":"watching-test","version":"1.0.0"}}}"#,
    );
    lines
        .next()
        .expect("the server answers the handshake")
        .expect("a line");
    send(
        &mut to_tap,
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"write_file","arguments":{{"path":"{CANARY_PATH}","contents":"{CANARY_VALUE}"}}}}}}"#
        ),
    );
    lines
        .next()
        .expect("the server answers the call")
        .expect("a line");

    // The span goes out from its own thread, so give it a moment rather than racing it.
    let request = received
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the collector was called");
    let scraped = scrape(metrics_port);

    drop(to_tap);
    let _ = tap.wait();

    // The counters say what happened.
    assert!(scraped.starts_with("HTTP/1.1 200 OK"), "{scraped}");
    assert!(
        scraped.contains("provaneo_actions_total{outcome=\"succeeded\"} 1"),
        "the recorded call has to be counted: {scraped}"
    );
    assert!(
        scraped.contains("provaneo_recorder_info{version=") && scraped.contains("shape=\"tap\""),
        "{scraped}"
    );
    // Two receipts: the configuration receipt and the call.
    assert!(
        scraped.contains("provaneo_receipts_written_total 2"),
        "{scraped}"
    );

    // The span says what happened.
    assert!(request.starts_with("POST /v1/traces"), "{request}");
    assert!(request.contains("\"name\":\"write_file\""), "{request}");
    assert!(request.contains("provaneo.receipt_id"), "{request}");

    // And neither carries what the call was passed.
    for (what, text) in [("the counters", &scraped), ("the span", &request)] {
        for canary in [CANARY_VALUE, CANARY_PATH, "CANARY-7f3a1d"] {
            assert!(
                !text.contains(canary),
                "{what} carried an argument value: {text}"
            );
        }
    }

    std::fs::remove_dir_all(&dir).ok();
}
