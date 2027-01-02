//! A runner that waits, against a stand-in control plane.
//!
//! `switch follow` is the half of the off switch that lets a plan be carried out while
//! nobody is at the machine holding the credentials. Everything it must NOT do is in
//! here: it must not promote, it must not carry out a plan its trust root does not cover,
//! and it must not treat a refusal about its own key as something to wait through.
//!
//! Gated on the `switch` feature, because the verb it drives is. Without the feature the
//! binary under test has no `switch` subcommand at all, so these would fail for the one
//! reason that is not a fault. CI runs them with the feature on.
#![cfg(feature = "switch")]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A stand-in that answers each request in turn and keeps what it was sent.
fn stand_in(answers: Vec<String>) -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = listener.local_addr().expect("address").port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { continue };
            let mut buffer = [0u8; 8192];
            let read = stream.read(&mut buffer).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&buffer[..read]).to_string());
            let answer = answers
                .get(index)
                .cloned()
                .unwrap_or_else(|| answers[answers.len() - 1].clone());
            let _ = stream.write_all(answer.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), rx)
}

fn answer(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

const SESSION: &str = r#"{"session_token":"prvs1.p.m","expires_in":3600,"tenant_id":"acme","scopes":["revocations:read","revocations:report"]}"#;

/// A plan signed by a key no trust root here knows. Whatever else is wrong with it, this
/// machine cannot accept it, which is the case under test.
const UNVERIFIABLE_PLAN: &str = r#"{"schema":"revocation-plan/v1","plan_id":"rvp_01MANXY43DPPB4JPBBEZKGT6RV","tenant_id":"acme","mode":"revoke","target":{"agent_id":"spiffe://acme.example/ns/prod/agent/refund-bot"},"reason":"a test","operator":{"subject":"s","idp":"https://acme.example"},"compiled_at":"2026-12-31T12:00:00.000Z","not_after":"2126-12-31T12:15:00.000Z","stage_order":[1,2,3,4,5],"stage_order_source":"default","stages":[{"stage":4,"name":"withdraw_application_access","steps":[{"step_id":"rvs_x_4_mcp-gateway","stage":4,"estate":"mcp-gateway","connector":"mcp-gateway/1","action":"disable_registration","params":{"agent_id":"spiffe://acme.example/ns/prod/agent/refund-bot"},"idempotency_key":"k","observed":null,"reach":"a sentence"}]}],"signature":{"alg":"ecdsa-p256-sha256","canonicalization":"jcs/rfc8785","key_id":"acme/epoch/1","value":"AAAA"}}"#;

fn ready(dir: &Path, control: &str) -> PathBuf {
    let out = Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .args([
            "init",
            "--dir",
            dir.to_str().expect("path"),
            "--tenant",
            "acme",
            "--fail-mode",
            "open",
            "--when-full",
            "keep-oldest",
        ])
        .output()
        .expect("init runs");
    assert!(out.status.success(), "init: {:?}", out);
    let config = dir.join("recorder.toml");
    let trust_root = dir.join("state").join("trust-root.json");
    std::fs::create_dir_all(dir.join("state")).expect("state");
    // A real trust root shape holding one key this plan was not signed with.
    std::fs::write(
        &trust_root,
        r#"{"schema":"trust-root/v1","issued_at":"2026-12-31T12:00:00.000Z","keys":[{"key_id":"acme/epoch/1","tenant_id":"acme","alg":"ecdsa-p256-sha256","not_before":"2026-01-01T00:00:00.000Z","not_after":"2027-12-31T23:59:59.000Z","public_key":{"kty":"EC","crv":"P-256","x":"RyFcEO8JZF1nHqPb9LqS8km9F-TdEfVSrajq9l_a6Dw","y":"zSxF0_dgSu0wjBtUrtErkxSYpphtFe3xU_1FXmAliKc"}}],"logs":[]}"#,
    )
    .expect("trust root");
    std::fs::write(dir.join("keys").join("executor.token"), "exk_test_key").expect("key file");
    let mut text = std::fs::read_to_string(&config).expect("config");
    text.push_str(&format!(
        "\n[switch]\ncontrol_plane = \"{control}\"\ntoken_file = \"keys/executor.token\"\ntrust_root = \"state/trust-root.json\"\nexecutor_id = \"exec-test\"\n\n[switch.estate.mcp-gateway]\naddress = \"http://127.0.0.1:1\"\ntoken_file = \"keys/executor.token\"\n"
    ));
    std::fs::write(&config, text).expect("config written");
    config
}

fn follow(config: &Path, dir: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .args(["switch", "follow", "--once", "--config"])
        .arg(config)
        .current_dir(dir)
        .output()
        .expect("follow runs")
}

fn tempdir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("provaneo-follow-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// A plan this machine cannot verify is named and left alone. It is not run, and no step
/// is reported for it: a runner that reported against a plan it could not check would be
/// writing into the record of an instruction it cannot prove was given.
#[test]
fn a_plan_the_trust_root_does_not_cover_is_named_and_not_run() {
    let (control, sent) = stand_in(vec![
        answer("200 OK", SESSION),
        answer(
            "200 OK",
            r#"{"work":[{"plan_id":"rvp_01MANXY43DPPB4JPBBEZKGT6RV","state":"executing","steps":1}]}"#,
        ),
        answer("200 OK", UNVERIFIABLE_PLAN),
    ]);
    let dir = tempdir("unverifiable");
    let config = ready(&dir, &control);

    let out = follow(&config, &dir);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "it keeps waiting: {out:?}");
    assert!(
        said.contains("rvp_01MANXY43DPPB4JPBBEZKGT6RV") && said.contains("not run"),
        "it says which plan and that it was not run: {said}"
    );

    let requests: Vec<String> = (0..3)
        .filter_map(|_| sent.recv_timeout(std::time::Duration::from_secs(5)).ok())
        .collect();
    assert!(
        !requests.iter().any(|r| r.contains("/execute")),
        "a runner never promotes: {requests:?}"
    );
    assert!(
        !requests.iter().any(|r| r.contains("/result")),
        "nothing is reported for a plan that was not accepted: {requests:?}"
    );
}

/// A preview is not work. Promotion takes a scope an executor key does not hold, and the
/// guardrail comparing the typed name belongs where somebody typed it.
#[test]
fn a_plan_nobody_promoted_is_left_where_it_is() {
    let (control, sent) = stand_in(vec![
        answer("200 OK", SESSION),
        answer(
            "200 OK",
            r#"{"work":[{"plan_id":"rvp_01MANXY43DPPB4JPBBEZKGT6RV","state":"planned","steps":1}]}"#,
        ),
    ]);
    let dir = tempdir("planned");
    let config = ready(&dir, &control);

    let out = follow(&config, &dir);
    assert!(out.status.success());
    // Three, not two: if it wrongly went on to fetch or promote the preview, that third
    // request is the evidence, and a test that collects only two cannot see it.
    let requests: Vec<String> = (0..3)
        .filter_map(|_| sent.recv_timeout(std::time::Duration::from_secs(2)).ok())
        .collect();
    assert!(
        requests.len() == 2 && requests[1].contains("/v1/executor/work"),
        "it asks once for a session and once for work, and then nothing: {requests:?}"
    );
    assert!(requests.len() == 2, "it asks for work: {requests:?}");
    assert!(
        !requests.iter().any(|r| r.contains("/execute")),
        "it must not promote the preview it found: {requests:?}"
    );
    assert!(
        !requests.iter().any(|r| r.contains("/plan")),
        "it does not even fetch a plan nobody promoted: {requests:?}"
    );
}

/// A key that cannot read the work list is a configuration fault, not an outage, so the
/// process stops and says which scopes an executor key holds. Waiting longer would hide it.
#[test]
fn a_key_that_may_not_read_the_work_list_stops_rather_than_waiting() {
    let (control, _sent) = stand_in(vec![
        answer("200 OK", SESSION),
        answer(
            "403 Forbidden",
            r#"{"code":"forbidden","message":"not allowed"}"#,
        ),
    ]);
    let dir = tempdir("forbidden");
    let config = ready(&dir, &control);

    let out = follow(&config, &dir);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "it stops: {out:?}");
    assert!(
        said.contains("revocations:read"),
        "it names the scopes an executor key holds: {said}"
    );
}

/// A plan with nothing left to do is listed until it settles, because disappearing from
/// the work list would read as settled when it is not. A runner leaves it alone, and does
/// not even fetch its document: carrying the plan out again would act on every estate a
/// second time, and a step result being idempotent on its own key hides that rather than
/// preventing it.
#[test]
fn a_plan_whose_steps_are_all_reported_is_left_alone() {
    let (control, sent) = stand_in(vec![
        answer("200 OK", SESSION),
        answer(
            "200 OK",
            r#"{"work":[{"plan_id":"rvp_01MANXY43DPPB4JPBBEZKGT6RV","state":"executing","steps":[]}]}"#,
        ),
    ]);
    let dir = tempdir("nothing-left");
    let config = ready(&dir, &control);

    let out = follow(&config, &dir);
    assert!(out.status.success(), "{out:?}");
    let requests: Vec<String> = (0..3)
        .filter_map(|_| sent.recv_timeout(std::time::Duration::from_secs(2)).ok())
        .collect();
    assert_eq!(
        requests.len(),
        2,
        "a session and a work list, and then nothing: {requests:?}"
    );
}
