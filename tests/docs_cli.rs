//! CLI tests for `s247 docs list` and `s247 docs show`.

mod common;

use s247::services::runtime::NO_DATABASE_HINT;
use s247::storage::documents::{
    ChunkRecord, DocumentStatus, PageRecord, StatusReason, UpsertOutcome, replace_chunks,
    set_status, upsert_page,
};
use s247::storage::open;
use s247::storage::runs::start_run;

fn seed_sample_corpus(data_dir: &std::path::Path) -> (i64, i64, i64) {
    let conn = open(data_dir.join("s247.db")).expect("open db");
    let run_id = start_run(
        &conn,
        &["https://www.site24x7.com/help/".to_string()],
        false,
    )
    .expect("start run");

    let long_body = "A".repeat(1650);
    let long_title =
        "Very Long Site24x7 Documentation Title Exceeding Sixty Characters For Table Truncation";

    let UpsertOutcome::Inserted { id: doc1 } = upsert_page(
        &conn,
        &PageRecord {
            canonical_url: "https://www.site24x7.com/help/admin/server-monitor.html",
            title: long_title,
            description: Some("Configure server monitoring."),
            breadcrumbs: Some("Home > Admin > Server Monitor"),
            clean_text: &long_body,
            raw_sha256: "raw-1",
            clean_sha256: "clean-1",
            http_status: 200,
            etag: Some("\"v1\""),
            last_modified: Some("Tue, 08 Dec 2026 00:00:00 GMT"),
        },
        run_id,
    )
    .expect("upsert 1") else {
        panic!("expected Inserted");
    };
    replace_chunks(
        &conn,
        doc1,
        &[
            ChunkRecord {
                index: 0,
                heading: Some("Setup"),
                section_path: "Server Monitor > Setup",
                content: "First chunk body.",
                char_count: 17,
                token_estimate: 5,
                chunk_hash: "ch1",
                stable_chunk_id: "sc1",
            },
            ChunkRecord {
                index: 1,
                heading: Some("Alerts"),
                section_path: "Server Monitor > Alerts",
                content: "Second chunk body.",
                char_count: 18,
                token_estimate: 5,
                chunk_hash: "ch2",
                stable_chunk_id: "sc2",
            },
        ],
    )
    .expect("chunks 1");

    let UpsertOutcome::Inserted { id: doc2 } = upsert_page(
        &conn,
        &PageRecord {
            canonical_url: "https://www.site24x7.com/help/admin/old-page.html",
            title: "Deprecated Page",
            description: None,
            breadcrumbs: None,
            clean_text: "Deprecated body.",
            raw_sha256: "raw-2",
            clean_sha256: "clean-2",
            http_status: 200,
            etag: None,
            last_modified: None,
        },
        run_id,
    )
    .expect("upsert 2") else {
        panic!("expected Inserted");
    };
    set_status(
        &conn,
        doc2,
        DocumentStatus::Missing,
        Some(StatusReason::Http404),
        run_id,
    )
    .expect("mark missing");

    let UpsertOutcome::Inserted { id: doc3 } = upsert_page(
        &conn,
        &PageRecord {
            canonical_url: "https://www.site24x7.com/help/admin/active-two.html",
            title: "Second Active Doc",
            description: Some("Second doc."),
            breadcrumbs: Some("Home > Admin"),
            clean_text: "Second active text.",
            raw_sha256: "raw-3",
            clean_sha256: "clean-3",
            http_status: 200,
            etag: None,
            last_modified: None,
        },
        run_id,
    )
    .expect("upsert 3") else {
        panic!("expected Inserted");
    };
    replace_chunks(
        &conn,
        doc3,
        &[ChunkRecord {
            index: 0,
            heading: None,
            section_path: "Second Active Doc",
            content: "Second active text.",
            char_count: 19,
            token_estimate: 5,
            chunk_hash: "ch3",
            stable_chunk_id: "sc3",
        }],
    )
    .expect("chunks 3");

    (doc1, doc2, doc3)
}

#[test]
fn docs_list_and_show_no_database_behavior() {
    let (mut list_human, dirs1) = common::s247();
    let out1 = list_human
        .args(["docs", "list"])
        .output()
        .expect("list human");
    assert_eq!(out1.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out1.stdout).expect("utf8").trim(),
        NO_DATABASE_HINT
    );
    assert!(!dirs1.data_path().join("s247.db").exists());

    let (mut list_json, dirs2) = common::s247();
    let out2 = list_json
        .args(["--json", "docs", "list"])
        .output()
        .expect("list json");
    assert_eq!(out2.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out2.stdout).expect("json");
    assert_eq!(parsed["documents"], serde_json::json!([]));
    assert_eq!(parsed["total"], 0);
    assert_eq!(parsed["database"], "not_created");
    assert!(!dirs2.data_path().join("s247.db").exists());

    let (mut show_human, _) = common::s247();
    let out3 = show_human
        .args(["docs", "show", "1"])
        .output()
        .expect("show human no db");
    assert_eq!(out3.status.code(), Some(1));
    assert!(out3.stdout.is_empty());
    let err3 = String::from_utf8(out3.stderr).expect("utf8");
    assert!(err3.contains(NO_DATABASE_HINT), "err3={err3}");
    assert!(err3.contains("document 1 not found"), "err3={err3}");

    let (mut show_json, _) = common::s247();
    let out4 = show_json
        .args(["--json", "docs", "show", "1"])
        .output()
        .expect("show json no db");
    assert_eq!(out4.status.code(), Some(1));
    let parsed4: serde_json::Value = serde_json::from_slice(&out4.stdout).expect("json");
    assert_eq!(parsed4["error"]["kind"], "not_found");
}

#[test]
fn docs_list_human_json_status_filter_and_limit() {
    let (mut cmd_human, dirs) = common::s247();
    let (doc1, doc2, _doc3) = seed_sample_corpus(&dirs.data_path());

    // Human list (all)
    let out_human = cmd_human.args(["docs", "list"]).output().expect("list");
    assert_eq!(out_human.status.code(), Some(0));
    let stdout = String::from_utf8(out_human.stdout).expect("utf8");
    assert!(stdout.contains("ID"));
    assert!(stdout.contains("STATUS"));
    assert!(stdout.contains("CHUNKS"));
    assert!(stdout.contains("TITLE"));
    assert!(stdout.contains("    https://www.site24x7.com/help/admin/server-monitor.html"));
    assert!(stdout.contains("…"));
    assert!(stdout.contains("Showing 3 of 3 documents (ACTIVE 2, MISSING 1, DISALLOWED 0)."));

    // JSON list with --status active and --limit 1
    let (mut cmd_json, _) = common::s247();
    let out_json = cmd_json
        .env("S247_DATA_DIR", dirs.data_path())
        .args([
            "--json", "docs", "list", "--status", "active", "--limit", "1",
        ])
        .output()
        .expect("list json filtered");
    assert_eq!(out_json.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out_json.stdout).expect("json");
    let docs_arr = parsed["documents"].as_array().expect("documents array");
    assert_eq!(docs_arr.len(), 1);
    assert_eq!(docs_arr[0]["id"], doc1);
    assert_eq!(
        docs_arr[0]["url"],
        "https://www.site24x7.com/help/admin/server-monitor.html"
    );
    assert_eq!(docs_arr[0]["status"], "ACTIVE");
    assert_eq!(docs_arr[0]["chunk_count"], 2);
    assert_eq!(parsed["total"], 2);
    assert_eq!(parsed["counts"]["active"], 2);
    assert_eq!(parsed["counts"]["missing"], 1);
    assert_eq!(parsed["counts"]["disallowed"], 0);
    assert_eq!(parsed["counts"]["active_chunks"], 3);

    // Filter --status missing
    let (mut cmd_missing, _) = common::s247();
    let out_missing = cmd_missing
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["--json", "docs", "list", "--status", "missing"])
        .output()
        .expect("list missing");
    assert_eq!(out_missing.status.code(), Some(0));
    let parsed_missing: serde_json::Value =
        serde_json::from_slice(&out_missing.stdout).expect("json");
    assert_eq!(
        parsed_missing["documents"].as_array().expect("arr").len(),
        1
    );
    assert_eq!(parsed_missing["documents"][0]["id"], doc2);
    assert_eq!(parsed_missing["documents"][0]["status_reason"], "http_404");

    // Empty filter result (--status disallowed)
    let (mut cmd_empty, _) = common::s247();
    let out_empty = cmd_empty
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["docs", "list", "--status", "disallowed"])
        .output()
        .expect("list empty");
    assert_eq!(out_empty.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(out_empty.stdout).expect("utf8").trim(),
        "No documents match."
    );
}

#[test]
fn docs_show_human_truncation_verbose_json_and_unknown_id() {
    let (mut cmd_show, dirs) = common::s247();
    let (doc1, doc2, _doc3) = seed_sample_corpus(&dirs.data_path());

    // Default show truncates content at 1500 chars and shows remaining count
    let out_default = cmd_show
        .args(["docs", "show", &doc1.to_string()])
        .output()
        .expect("show default");
    assert_eq!(out_default.status.code(), Some(0));
    let stdout = String::from_utf8(out_default.stdout).expect("utf8");
    assert!(stdout.contains(&format!("ID:           {doc1}")));
    assert!(stdout.contains("Breadcrumbs:  Home > Admin > Server Monitor"));
    assert!(stdout.contains("Description:  Configure server monitoring."));
    assert!(stdout.contains("HTTP status:  200"));
    assert!(stdout.contains("Chunks:"));
    assert!(stdout.contains("  [0] Server Monitor > Setup (17 chars)"));
    assert!(stdout.contains("  [1] Server Monitor > Alerts (18 chars)"));
    assert!(stdout.contains("Content:"));
    assert!(stdout.contains("… (150 more chars; use -v to show all)"));
    assert!(!stdout.contains(&"A".repeat(1650)));

    // -v shows full clean_text without truncation line
    let (mut cmd_verbose, _) = common::s247();
    let out_verbose = cmd_verbose
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["-v", "docs", "show", &doc1.to_string()])
        .output()
        .expect("show -v");
    assert_eq!(out_verbose.status.code(), Some(0));
    let verbose_stdout = String::from_utf8(out_verbose.stdout).expect("utf8");
    assert!(verbose_stdout.contains(&"A".repeat(1650)));
    assert!(!verbose_stdout.contains("use -v to show all"));

    // Status with reason shown for MISSING doc
    let (mut cmd_missing, _) = common::s247();
    let out_missing = cmd_missing
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["docs", "show", &doc2.to_string()])
        .output()
        .expect("show missing");
    assert_eq!(out_missing.status.code(), Some(0));
    assert!(
        String::from_utf8(out_missing.stdout)
            .expect("utf8")
            .contains("Status:       MISSING (http_404)")
    );

    // JSON show returns full clean_text and all DocumentDetail fields
    let (mut cmd_json, _) = common::s247();
    let out_json = cmd_json
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["--json", "docs", "show", &doc1.to_string()])
        .output()
        .expect("show json");
    assert_eq!(out_json.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out_json.stdout).expect("json");
    assert_eq!(parsed["id"], doc1);
    assert_eq!(
        parsed["canonical_url"],
        "https://www.site24x7.com/help/admin/server-monitor.html"
    );
    assert_eq!(parsed["clean_text"], "A".repeat(1650));
    assert_eq!(parsed["char_count"], 1650);
    assert_eq!(parsed["etag"], "\"v1\"");
    assert_eq!(parsed["chunks"].as_array().expect("chunks").len(), 2);
    assert_eq!(parsed["chunks"][0]["stable_chunk_id"], "sc1");

    // Unknown ID exits 1 with kind not_found
    let (mut cmd_unknown, _) = common::s247();
    let out_unknown = cmd_unknown
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["--json", "docs", "show", "99999"])
        .output()
        .expect("show unknown");
    assert_eq!(out_unknown.status.code(), Some(1));
    let parsed_err: serde_json::Value = serde_json::from_slice(&out_unknown.stdout).expect("json");
    assert_eq!(parsed_err["error"]["kind"], "not_found");
}
