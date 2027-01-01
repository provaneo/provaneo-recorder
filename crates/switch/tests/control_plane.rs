//! How the executor authenticates to the control plane, against a stand-in that answers
//! the way the real one does.
//!
//! This exists because of a real failure. On 29 December the first run against the hosted
//! service stopped at `401: this is not a session token`: the executor put the contents of
//! `token_file` straight into the authorization header, and that file holds the executor
//! key, which no tenant route accepts. The key buys a session at `POST /v1/session` and the
//! session is what every other route takes. Nothing caught it because nothing here had ever
//! spoken to anything but a development control plane that accepted whatever it was sent.

use recorder_switch::http::ControlPlane;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

/// Waiting for a request that never comes is a failure, never a hang: a test that stops
/// answering teaches people to kill the suite rather than read it.
fn next(sent: &mpsc::Receiver<String>) -> String {
    sent.recv_timeout(Duration::from_secs(5))
        .expect("the executor sent fewer requests than this test expects")
}

/// A stand-in that answers each request from `answers` in turn and reports what it was sent.
fn stand_in(answers: Vec<&'static str>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = listener.local_addr().expect("address").port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            // Read until the whole request is in hand, headers and body. One read() is not
            // enough: a client is free to write the body in a packet of its own, and on 31
            // December it did, which made a test asserting on the body fail about one run
            // in three with the body simply absent. A stand-in that reports half a request
            // teaches people to rerun the suite until it passes.
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap_or(0);
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&request).to_string();
                let Some(head_end) = text.find("\r\n\r\n") else {
                    continue;
                };
                let length = text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())?
                    })
                    .unwrap_or(0);
                if request.len() >= head_end + 4 + length {
                    break;
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&request).to_string());
            let answer = answers
                .get(index)
                .copied()
                .unwrap_or(answers[answers.len() - 1]);
            let _ = stream.write_all(answer.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), rx)
}

fn answer(status: &str, body: &'static str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn key_file(contents: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!(
        "executor-key-{}-{:?}.txt",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&path, contents).expect("writes");
    path
}

const SESSION: &str = r#"{"session_token":"prvs1.payload.mac","expires_in":3600,"expires_at":"2026-12-29T17:00:00Z","tenant_id":"ten_test","scopes":["revocations:read","revocations:report"]}"#;
const PLAN: &str = r#"{"plan_id":"rvp_1","state":"executing"}"#;

#[test]
fn the_key_is_exchanged_for_a_session_and_the_session_is_what_the_route_sees() {
    let session = answer("200 OK", SESSION).leak();
    let plan = answer("200 OK", PLAN).leak();
    let (base, sent) = stand_in(vec![session, plan]);
    let control = ControlPlane::new(&base, &key_file("exk_the_executor_key"), 2000);

    control.read("rvp_1").expect("the plan is read");

    let first = next(&sent);
    assert!(
        first.starts_with("POST /v1/session"),
        "the key must be exchanged before anything else is asked for, not sent to the \
         route that wants a session. First request was:\n{first}"
    );
    assert!(
        first.contains("exk_the_executor_key"),
        "the exchange carries the key from the file"
    );

    let second = next(&sent);
    assert!(second.starts_with("GET /v1/revocations/rvp_1"));
    assert!(
        second.contains("prvs1.payload.mac"),
        "the route must see the session token the exchange returned, never the key itself"
    );
    assert!(
        !second.contains("exk_the_executor_key"),
        "the executor key must never reach a route that did not issue it"
    );
}

#[test]
fn one_exchange_serves_every_later_call() {
    let session = answer("200 OK", SESSION).leak();
    let plan = answer("200 OK", PLAN).leak();
    let (base, sent) = stand_in(vec![session, plan, plan, plan]);
    let control = ControlPlane::new(&base, &key_file("exk_one"), 2000);

    control.read("rvp_1").expect("read");
    control.read("rvp_1").expect("read again");

    let requests: Vec<String> = (0..3).map(|_| next(&sent)).collect();
    let exchanges = requests
        .iter()
        .filter(|r| r.starts_with("POST /v1/session"))
        .count();
    assert_eq!(
        exchanges, 1,
        "a session lasts an hour, so asking for a new one on every call would turn one \
         switch-off into a dozen sign-ins"
    );
}

#[test]
fn a_session_that_died_mid_run_is_exchanged_again_rather_than_failing_the_run() {
    let session = answer("200 OK", SESSION).leak();
    let expired = answer(
        "401 Unauthorized",
        r#"{"message":"this session has expired"}"#,
    )
    .leak();
    let plan = answer("200 OK", PLAN).leak();
    let (base, sent) = stand_in(vec![session, expired, session, plan]);
    let control = ControlPlane::new(&base, &key_file("exk_expiring"), 2000);

    control
        .read("rvp_1")
        .expect("a session that expired between two steps is not the operator's problem");

    let requests: Vec<String> = (0..4).map(|_| next(&sent)).collect();
    assert!(requests[0].starts_with("POST /v1/session"));
    assert!(requests[1].starts_with("GET /v1/revocations"));
    assert!(
        requests[2].starts_with("POST /v1/session"),
        "a 401 means the session died, so the key is exchanged again"
    );
    assert!(requests[3].starts_with("GET /v1/revocations"));
}

#[test]
fn a_refusal_that_is_not_about_the_session_is_reported_once_and_not_retried_for_ever() {
    let session = answer("200 OK", SESSION).leak();
    let forbidden = answer(
        "403 Forbidden",
        r#"{"message":"this key may not report steps"}"#,
    )
    .leak();
    let (base, _sent) = stand_in(vec![session, forbidden]);
    let control = ControlPlane::new(&base, &key_file("exk_forbidden"), 2000);

    let error = control
        .read("rvp_1")
        .expect_err("403 is an answer, not an outage");
    assert!(
        error.contains("403") && error.contains("may not report steps"),
        "the control plane's own sentence reaches the person at the keyboard: {error}"
    );
}

/// Finding work is a read, so it goes through the same exchange as everything else, and
/// the answer it believes carries identifiers rather than a plan: the signed bytes come
/// from `/plan` and are checked against the trust root this machine was given.
#[test]
fn the_work_list_is_read_with_a_session_and_carries_identifiers_only() {
    let session = answer("200 OK", SESSION).leak();
    let work = answer(
        "200 OK",
        r#"{"work":[{"plan_id":"rvp_1","state":"executing","steps":2},{"plan_id":"rvp_2","state":"planned"}]}"#,
    )
    .leak();
    let (base, sent) = stand_in(vec![session, work]);
    let control = ControlPlane::new(&base, &key_file("exk_work"), 2000);

    let found = control.work().expect("the work list is read");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].plan_id, "rvp_1");
    assert_eq!(found[0].state, "executing");
    assert_eq!(found[1].state, "planned");

    let first = next(&sent);
    assert!(first.starts_with("POST /v1/session"));
    let second = next(&sent);
    assert!(
        second.starts_with("GET /v1/executor/work"),
        "work is asked for at its own address. Second request was:\n{second}"
    );
    assert!(second.contains("prvs1.payload.mac"));
}

/// Nothing waiting is the ordinary state of an off switch, so it reads as an empty list
/// rather than as a failure. A runner that treated it as an error would print a line every
/// few seconds for weeks and teach its operator to stop reading.
#[test]
fn nothing_waiting_is_an_empty_list_and_not_a_failure() {
    let session = answer("200 OK", SESSION).leak();
    let empty = answer("200 OK", r#"{"work":[]}"#).leak();
    let (base, _sent) = stand_in(vec![session, empty]);
    let control = ControlPlane::new(&base, &key_file("exk_empty"), 2000);

    assert_eq!(control.work().expect("an empty list is an answer").len(), 0);
}

/// An answer that is not a work list is a fault worth naming, because the alternative is a
/// runner that waits for ever against something that is not the control plane.
#[test]
fn an_answer_without_a_work_list_is_refused_rather_than_read_as_nothing_waiting() {
    let session = answer("200 OK", SESSION).leak();
    let odd = answer("200 OK", r#"{"ok":true}"#).leak();
    let (base, _sent) = stand_in(vec![session, odd]);
    let control = ControlPlane::new(&base, &key_file("exk_odd"), 2000);

    let error = control.work().expect_err("this is not a work list");
    assert!(
        error.contains("without a work list"),
        "the refusal says what was missing: {error}"
    );
}

/// The promote body's member name, asserted against the live service's own reading of it.
///
/// Added 31 December 2026 after the first promote from this client against the hosted
/// service was refused three times with `target_mismatch` and the sentence "The name you
/// typed does not match agent:refund-bot", while the body carried exactly that name. The
/// service reads `confirm_target`; this client sent `typed_target`. Both suites passed
/// throughout, because the development control plane read the same name this client sent
/// and CONTRACT.md named neither, so there was nothing anywhere for the two to disagree
/// with. A field name nobody compares is a contract nobody has.
#[test]
fn the_typed_target_travels_under_the_name_the_service_reads() {
    let session = answer("200 OK", SESSION).leak();
    let promoted = answer(
        "200 OK",
        r#"{"plan":{"plan_id":"rvp_1"},"started_at":"2026-12-31T13:19:00Z"}"#,
    )
    .leak();
    let (base, sent) = stand_in(vec![session, promoted]);
    let control = ControlPlane::new(&base, &key_file("exk_promote"), 2000);

    control
        .execute("rvp_1", "agent:refund-bot")
        .expect("the promote is accepted");

    let _ = next(&sent);
    let promote = next(&sent);
    assert!(
        promote.contains(r#""confirm_target":"agent:refund-bot""#),
        "the target must travel as confirm_target, which is the member the service reads. \
         Sent:\n{promote}"
    );
    assert!(
        !promote.contains("typed_target"),
        "sending both names would let the two drift apart again without anything failing"
    );
}
