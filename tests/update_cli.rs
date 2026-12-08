//! Offline CLI tests for `s247 update` using the compiled binary.

mod common;

use std::fs;

use s247::services::lock::RunLock;

#[test]
fn out_of_scope_seed_fails_before_any_fetch_or_db_creation() {
    let (mut json_cmd, dirs) = common::s247();
    let json_out = json_cmd
        .args(["--json", "update", "--seed", "https://example.com/"])
        .output()
        .expect("run s247 update --json");

    assert_eq!(json_out.status.code(), Some(1));
    assert!(json_out.stderr.is_empty());
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("valid JSON error");
    assert_eq!(parsed["error"]["kind"], "crawl");
    let msg = parsed["error"]["message"].as_str().expect("message");
    assert!(msg.contains("example.com"), "msg={msg}");
    assert!(
        !dirs.data_path().join("s247.db").exists(),
        "must not create DB when seed validation fails"
    );

    let (mut human_cmd, dirs2) = common::s247();
    let human_out = human_cmd
        .args(["update", "--seed", "https://www.site24x7.eu/help/"])
        .output()
        .expect("run s247 update human");

    assert_eq!(human_out.status.code(), Some(1));
    assert!(human_out.stdout.is_empty());
    let stderr = String::from_utf8(human_out.stderr).expect("utf8");
    assert!(stderr.contains("site24x7.eu"), "stderr={stderr}");
    assert!(!dirs2.data_path().join("s247.db").exists());
}

#[test]
fn seed_file_with_out_of_scope_line_or_no_seeds_fails_with_crawl_error() {
    let (mut cmd, dirs) = common::s247();
    let seed_file = dirs.config_path().join("seeds.txt");
    fs::write(
        &seed_file,
        "# comment line\n\n  https://www.site24x7.com/help/  \nhttps://example.com/bad\n",
    )
    .expect("write seed file");

    let out = cmd
        .args([
            "--json",
            "update",
            "--seed-file",
            seed_file.to_str().expect("utf8"),
        ])
        .output()
        .expect("run s247 update --seed-file");

    assert_eq!(out.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON error");
    assert_eq!(parsed["error"]["kind"], "crawl");
    assert!(
        parsed["error"]["message"]
            .as_str()
            .expect("msg")
            .contains("example.com")
    );
    assert!(!dirs.data_path().join("s247.db").exists());

    // Seed file with only comments/blank lines fails without falling back to default seeds.
    let (mut empty_cmd, dirs2) = common::s247();
    let empty_file = dirs2.config_path().join("empty_seeds.txt");
    fs::write(&empty_file, "# only comments\n   \n").expect("write empty seed file");

    let empty_out = empty_cmd
        .args([
            "--json",
            "update",
            "--seed-file",
            empty_file.to_str().expect("utf8"),
        ])
        .output()
        .expect("run empty seed file");
    assert_eq!(empty_out.status.code(), Some(1));
    let parsed_empty: serde_json::Value =
        serde_json::from_slice(&empty_out.stdout).expect("valid JSON error");
    assert_eq!(parsed_empty["error"]["kind"], "crawl");
    assert!(!dirs2.data_path().join("s247.db").exists());
}

#[test]
fn held_run_lock_exits_1_with_kind_busy() {
    let (mut cmd, dirs) = common::s247();
    let _held_lock = RunLock::try_acquire(&dirs.data_path()).expect("acquire lock");

    let out = cmd
        .args([
            "--json",
            "update",
            "--seed",
            "https://www.site24x7.com/help/",
        ])
        .output()
        .expect("run s247 update while locked");

    assert_eq!(out.status.code(), Some(1));
    assert!(out.stderr.is_empty());
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON error");
    assert_eq!(parsed["error"]["kind"], "busy");
    assert!(
        parsed["error"]["message"]
            .as_str()
            .expect("msg")
            .contains("s247.lock")
    );

    let (mut human_cmd, dirs2) = common::s247();
    let _held_lock2 = RunLock::try_acquire(&dirs2.data_path()).expect("acquire lock 2");
    let human_out = human_cmd
        .args(["update", "--seed", "https://www.site24x7.com/help/"])
        .output()
        .expect("run human locked");
    assert_eq!(human_out.status.code(), Some(1));
    let stderr = String::from_utf8(human_out.stderr).expect("utf8");
    assert!(stderr.contains("already running"), "stderr={stderr}");
}
