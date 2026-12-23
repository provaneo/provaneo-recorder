//! What the recorder says it wrote has to match what is on disk. A component whose whole
//! promise is evidence cannot report receipts it discarded as receipts it kept, so this
//! fills the spool past its cap on purpose and compares the summary with the file.

use std::process::Command;

fn run(dir: &std::path::Path, overflow: &str) -> (String, usize) {
    let spool = dir.join("receipts.jsonl");
    let _ = std::fs::remove_file(&spool);
    let _ = std::fs::remove_file(dir.join("chain.json"));

    let config = dir.join(format!("{overflow}.toml"));
    std::fs::write(
        &config,
        format!(
            r#"schema = "recorder/v1"
[recorder]
shape = "tap"
fail_mode = "fail_open"
estate = "cap-test"
[tenant]
id = "ten_cap"
epoch = "2026-12"
private_key = "{key}"
[spool]
path = "{spool}"
max_bytes = 12000
overflow = "{overflow}"
"#,
            key = dir.join("tenant.private").display(),
            spool = spool.display(),
        ),
    )
    .expect("config");

    let out = Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .args(["replay", "--config"])
        .arg(&config)
        .arg(dir.join("capture.jsonl"))
        .output()
        .expect("the recorder runs");
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    let on_disk = std::fs::read_to_string(&spool)
        .map(|text| text.lines().count())
        .unwrap_or(0);
    (said, on_disk)
}

#[test]
fn what_it_says_it_wrote_is_what_is_on_disk() {
    let dir = std::env::temp_dir().join(format!("provaneo-cap-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");

    let keygen = Command::new(env!("CARGO_BIN_EXE_provaneo-recorder"))
        .arg("keygen")
        .arg("--out")
        .arg(dir.join("tenant"))
        .output()
        .expect("keygen runs");
    assert!(keygen.status.success(), "keygen: {keygen:?}");

    // One captured exchange, repeated until the spool cannot hold them all.
    let one = std::fs::read_to_string("../recorder-core/fixtures/mcp/01-tool-call-succeeded.json")
        .map(|text| {
            serde_json::from_str::<serde_json::Value>(&text).expect("a fixture is one entry")
        })
        .expect("the fixture is readable");
    let capture: String = (0..120)
        .map(|_| format!("{}\n", serde_json::to_string(&one).expect("an entry")))
        .collect();
    std::fs::write(dir.join("capture.jsonl"), capture).expect("capture");

    for overflow in ["stop", "drop_newest", "drop_oldest"] {
        let (said, on_disk) = run(&dir, overflow);
        let summary = said
            .lines()
            .find(|line| line.contains(" written and"))
            .unwrap_or_else(|| panic!("no summary for {overflow}: {said}"));
        let dropped: usize = summary
            .split("written and ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or_else(|| panic!("no dropped count in: {summary}"));

        assert!(
            dropped > 0,
            "the spool should have overflowed with {overflow}: {summary}"
        );
        if overflow != "drop_oldest" {
            // drop_oldest writes every receipt and then removes older ones, so its written
            // count is the whole capture by design. The other two must match the file.
            let kept: usize = summary
                .split("provaneo-recorder: ")
                .nth(1)
                .and_then(|rest| rest.split(' ').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("no written count in: {summary}"));
            assert_eq!(
                kept, on_disk,
                "{overflow}: said it wrote {kept}, the file holds {on_disk}"
            );
        }
        assert!(on_disk > 0, "{overflow}: nothing was kept at all");
    }
}
