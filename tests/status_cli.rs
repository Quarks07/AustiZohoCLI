mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use s247::crawler::chunk::embedding_input;
use s247::hashing::sha256_hex;
use s247::ollama::{OllamaClient, OllamaEndpoint, OllamaError, Timeouts};
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
};
use s247::storage::embeddings::{EmbeddingRow, pending_chunks, upsert_embeddings};
use s247::storage::open;
use s247::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

fn client_for(url: &str) -> OllamaClient {
    let ep = OllamaEndpoint::parse(url).expect("valid endpoint");
    OllamaClient::new(
        &ep,
        Timeouts {
            probe: Duration::from_secs(2),
            request: Duration::from_secs(5),
        },
    )
    .expect("build client")
}

#[test]
fn ollama_client_version_and_tags_ok() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest", "llama3.2:latest"]);
    let client = client_for(server.url());

    let ver = client.version().expect("version ok");
    assert_eq!(ver.version, "0.40.21");

    let models = client.list_models().expect("tags ok");
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].name, "nomic-embed-text:latest");
    assert_eq!(
        models[0].digest.as_deref(),
        Some("sha256:fake-nomic-embed-text:latest")
    );
    assert_eq!(models[1].name, "llama3.2:latest");
}

#[test]
fn ollama_client_tags_accepts_model_field_fallback() {
    let server = common::FakeOllama::start_with_handler(|req| {
        let resp = tiny_http::Response::from_string(
            r#"{"models":[{"model":"llama3.2:latest","digest":null}]}"#,
        )
        .with_status_code(200);
        let _ = req.respond(resp);
    });
    let client = client_for(server.url());
    let models = client.list_models().expect("tags ok with model fallback");
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].name, "llama3.2:latest");
}

#[test]
fn ollama_client_does_not_follow_302_redirect() {
    let followed = Arc::new(AtomicBool::new(false));
    let followed_bg = Arc::clone(&followed);
    let server = common::FakeOllama::start_with_handler(move |req| {
        if req.url() == "/redirected" {
            followed_bg.store(true, Ordering::Relaxed);
            let _ = req.respond(tiny_http::Response::from_string(r#"{"version":"0.1"}"#));
            return;
        }
        let loc = tiny_http::Header::from_bytes("Location", "/redirected").expect("header");
        let resp = tiny_http::Response::from_string("")
            .with_status_code(302)
            .with_header(loc);
        let _ = req.respond(resp);
    });

    let client = client_for(server.url());
    let err = client.version().expect_err("302 must error");
    assert!(matches!(err, OllamaError::Redirect { status: 302 }));
    assert!(err.to_string().contains("unexpected redirect"));
    assert!(err.to_string().contains("not followed"));
    assert!(!followed.load(Ordering::Relaxed));
}

#[test]
fn ollama_client_maps_500_to_http_error() {
    let server = common::FakeOllama::start_with_handler(|req| {
        let _ = req.respond(tiny_http::Response::from_string("err").with_status_code(500));
    });
    let client = client_for(server.url());
    let err = client.version().expect_err("500 must error");
    assert!(matches!(err, OllamaError::Http { status: 500 }));
}

#[test]
fn ollama_client_maps_malformed_json_to_invalid_response() {
    let server = common::FakeOllama::start_with_handler(|req| {
        let _ = req.respond(tiny_http::Response::from_string("{not json").with_status_code(200));
    });
    let client = client_for(server.url());
    let err = client.version().expect_err("malformed json must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn ollama_client_rejects_oversized_body_over_1_mib() {
    let oversized = "x".repeat(1024 * 1024 + 64);
    let server = common::FakeOllama::start_with_handler(move |req| {
        let _ =
            req.respond(tiny_http::Response::from_string(oversized.clone()).with_status_code(200));
    });
    let client = client_for(server.url());
    let err = client.version().expect_err("oversized body must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn ollama_client_closed_port_is_unreachable() {
    let closed_url = common::closed_port_url();
    let client = client_for(&closed_url);
    let err = client.version().expect_err("closed port must error");
    assert!(matches!(err, OllamaError::Unreachable(_)), "got {err:?}");
}

#[test]
fn ollama_client_pins_localhost_to_loopback() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest"]);
    let localhost_url = server.url().replace("127.0.0.1", "localhost");
    let client = client_for(&localhost_url);
    let ver = client.version().expect("localhost resolves to 127.0.0.1");
    assert_eq!(ver.version, "0.40.21");
}

#[test]
fn status_unreachable_ollama_exits_0_and_is_read_only() {
    let (mut cmd, dirs) = common::s247();
    let nonexistent_cfg = dirs.config_path().join("nested_cfg");
    let nonexistent_data = dirs.data_path().join("nested_data");

    let human = cmd
        .env("S247_CONFIG_DIR", &nonexistent_cfg)
        .env("S247_DATA_DIR", &nonexistent_data)
        .arg("status")
        .output()
        .expect("run status");
    assert_eq!(human.status.code(), Some(0));
    assert!(
        !nonexistent_cfg.exists(),
        "status must not create config_dir"
    );
    assert!(
        !nonexistent_data.exists(),
        "status must not create data_dir"
    );

    let stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(stdout.contains(&format!("v{}", env!("CARGO_PKG_VERSION"))));
    assert!(stdout.contains("not found, using defaults"));
    assert!(stdout.contains("CONFIGURED"));
    assert!(stdout.contains("Ollama server"));
    assert!(stdout.contains("UNAVAILABLE"));
    assert!(stdout.contains("Setup needed:"));
    assert!(stdout.contains("Ready: no."));

    let (mut json_cmd, dirs2) = common::s247();
    let nonexistent_data2 = dirs2.data_path().join("nested_data");
    let json_out = json_cmd
        .env("S247_DATA_DIR", &nonexistent_data2)
        .args(["status", "--json"])
        .output()
        .expect("run status json");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("json");
    assert_eq!(parsed["ready"], false);
    assert_eq!(parsed["config_file"]["state"], "not_found");
    assert_eq!(parsed["data_dir"]["state"], "CONFIGURED");
    assert!(!parsed["setup_steps"].as_array().expect("steps").is_empty());
    let ollama = parsed["components"]
        .as_array()
        .expect("components")
        .iter()
        .find(|c| c["id"] == "ollama")
        .expect("ollama component");
    assert_eq!(ollama["state"], "UNAVAILABLE");
}

#[test]
fn status_missing_chat_model_and_tag_mismatch() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest", "llama3.2:1b"]);

    let (mut cmd, _dirs) = common::s247();
    let human = cmd
        .env("S247_OLLAMA_URL", server.url())
        .arg("status")
        .output()
        .expect("run status");
    assert_eq!(human.status.code(), Some(0));
    let stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(stdout.contains("0.40.21"));
    assert!(stdout.contains("llama3.2 not installed"));
    assert!(stdout.contains("ollama pull llama3.2"));
    assert!(!stdout.contains("ollama pull nomic-embed-text"));
    assert!(stdout.contains("Ready: no."));

    let (mut json_cmd, _dirs2) = common::s247();
    let json_out = json_cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["status", "--json"])
        .output()
        .expect("run status json");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("json");
    assert_eq!(parsed["ready"], false);
    let comps = parsed["components"].as_array().expect("components");
    assert_eq!(
        comps.iter().find(|c| c["id"] == "ollama").expect("ollama")["state"],
        "AVAILABLE"
    );
    assert_eq!(
        comps
            .iter()
            .find(|c| c["id"] == "embedding_model")
            .expect("embed")["state"],
        "AVAILABLE"
    );
    assert_eq!(
        comps
            .iter()
            .find(|c| c["id"] == "chat_model")
            .expect("chat")["state"],
        "UNAVAILABLE"
    );
    assert_eq!(
        parsed["setup_steps"],
        serde_json::json!([
            "Download the chat model: ollama pull llama3.2",
            "Download the docs: s247 update",
            "Build the search index: s247 index"
        ])
    );
}

fn seed_status_db(data_dir: &std::path::Path, embedded_count: usize) {
    let conn = open(data_dir.join("s247.db")).expect("open seeded db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    for (idx, (url, title)) in [
        (
            "https://www.site24x7.com/help/alerts.html",
            "Alert settings",
        ),
        ("https://www.site24x7.com/help/linux.html", "Linux agent"),
    ]
    .into_iter()
    .enumerate()
    {
        let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
            &conn,
            &PageRecord {
                canonical_url: url,
                title,
                description: None,
                breadcrumbs: None,
                clean_text: "Sample body text",
                raw_sha256: "raw",
                clean_sha256: url,
                http_status: 200,
                etag: None,
                last_modified: None,
            },
            run_id,
        )
        .expect("insert page") else {
            panic!("expected Inserted");
        };
        let hash = sha256_hex(embedding_input(title, "Sample body text").as_bytes());
        replace_chunks(
            &conn,
            doc_id,
            &[ChunkRecord {
                index: 0,
                heading: Some(title),
                section_path: title,
                content: "Sample body text",
                char_count: 16,
                token_estimate: 4,
                chunk_hash: &hash,
                stable_chunk_id: &format!("chunk-{idx}"),
            }],
        )
        .expect("replace chunks");
    }

    if embedded_count > 0 {
        let pending = pending_chunks(&conn, "nomic-embed-text", None, true).expect("pending");
        let rows: Vec<EmbeddingRow<'_>> = pending
            .iter()
            .take(embedded_count)
            .map(|p| EmbeddingRow {
                chunk_id: p.chunk_id,
                stable_chunk_id: &p.stable_chunk_id,
                chunk_hash: &p.chunk_hash,
                model_name: "nomic-embed-text",
                model_digest: Some("sha256:fake"),
                vector: &[1.0, 0.0, 0.0, 0.0],
            })
            .collect();
        upsert_embeddings(&conn, &rows).expect("upsert embeddings");
    }

    finish_run(
        &conn,
        run_id,
        RunStatus::Completed,
        &RunCounters {
            visited: 2,
            new: 2,
            ..RunCounters::default()
        },
        None,
    )
    .expect("finish_run");
}

#[test]
fn status_with_both_models_covers_no_db_unindexed_partial_and_full_db() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest", "llama3.2:latest"]);

    // 1. No DB yet: ready is false and setup steps ask for update + index.
    let (mut no_db_cmd, _no_db_dirs) = common::s247();
    let no_db_human = no_db_cmd
        .env("S247_OLLAMA_URL", server.url())
        .arg("status")
        .output()
        .expect("run status no db");
    assert_eq!(no_db_human.status.code(), Some(0));
    let no_db_stdout = String::from_utf8(no_db_human.stdout).expect("utf8");
    assert!(no_db_stdout.contains("(not created yet)"));
    assert!(no_db_stdout.contains("never run"));
    assert!(no_db_stdout.contains("nothing indexed yet"));
    assert!(no_db_stdout.contains("needs an index"));
    assert!(no_db_stdout.contains("Download the docs: s247 update"));
    assert!(no_db_stdout.contains("Build the search index: s247 index"));
    assert!(no_db_stdout.contains("Ready: no."));

    let (mut no_db_json_cmd, _no_db_dirs2) = common::s247();
    let no_db_json = no_db_json_cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["status", "--json"])
        .output()
        .expect("run status json no db");
    assert_eq!(no_db_json.status.code(), Some(0));
    let parsed_no_db: serde_json::Value = serde_json::from_slice(&no_db_json.stdout).expect("json");
    assert_eq!(parsed_no_db["ready"], false);
    assert!(parsed_no_db["knowledge_base"].is_null());

    // 2. Seeded DB with 0 embeddings.
    let (mut unindexed_cmd, dirs) = common::s247();
    seed_status_db(&dirs.data_path(), 0);
    let unindexed_human = unindexed_cmd
        .env("S247_OLLAMA_URL", server.url())
        .arg("status")
        .output()
        .expect("run status unindexed");
    assert_eq!(unindexed_human.status.code(), Some(0));
    let unindexed_stdout = String::from_utf8(unindexed_human.stdout).expect("utf8");
    assert!(unindexed_stdout.contains("2 active documents, 2 chunks"));
    assert!(unindexed_stdout.contains("last run #1 COMPLETED at "));
    assert!(unindexed_stdout.contains(", 2 pages"));
    assert!(unindexed_stdout.contains("nothing indexed yet"));
    assert!(unindexed_stdout.contains("needs an index"));
    assert!(!unindexed_stdout.contains("Download the docs: s247 update"));
    assert!(unindexed_stdout.contains("Build the search index: s247 index"));
    assert!(unindexed_stdout.contains("Ready: no."));

    // 3. Partly indexed DB (1/2 chunks): ready is true, search is AVAILABLE, setup step remains.
    let mut partial_dirs_conn = open(dirs.data_path().join("s247.db")).expect("open");
    let pending = pending_chunks(&partial_dirs_conn, "nomic-embed-text", None, true).expect("pend");
    upsert_embeddings(
        &partial_dirs_conn,
        &[EmbeddingRow {
            chunk_id: pending[0].chunk_id,
            stable_chunk_id: &pending[0].stable_chunk_id,
            chunk_hash: &pending[0].chunk_hash,
            model_name: "nomic-embed-text",
            model_digest: Some("sha256:fake"),
            vector: &[1.0, 0.0, 0.0, 0.0],
        }],
    )
    .expect("upsert 1");
    drop(partial_dirs_conn);

    let mut partial_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let partial_out = partial_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", "__s247_test_disabled__")
        .args(["status", "--json"])
        .output()
        .expect("run status partial json");
    assert_eq!(partial_out.status.code(), Some(0));
    let parsed_partial: serde_json::Value =
        serde_json::from_slice(&partial_out.stdout).expect("json");
    assert_eq!(parsed_partial["ready"], true);
    assert_eq!(parsed_partial["knowledge_base"]["documents"]["active"], 2);
    assert_eq!(parsed_partial["knowledge_base"]["chunks"], 2);
    assert_eq!(parsed_partial["knowledge_base"]["embedded_current"], 1);
    assert_eq!(
        parsed_partial["setup_steps"],
        serde_json::json!(["Build the search index: s247 index"])
    );
    let partial_comps = parsed_partial["components"].as_array().expect("comps");
    assert_eq!(
        partial_comps
            .iter()
            .find(|c| c["id"] == "search")
            .expect("search")["state"],
        "AVAILABLE"
    );
    assert_eq!(
        partial_comps
            .iter()
            .find(|c| c["id"] == "answers")
            .expect("answers")["state"],
        "OPERATIONAL"
    );

    // 4. Fully indexed DB (2/2 chunks): ready is true, setup_steps empty, search OPERATIONAL.
    partial_dirs_conn = open(dirs.data_path().join("s247.db")).expect("open");
    upsert_embeddings(
        &partial_dirs_conn,
        &[EmbeddingRow {
            chunk_id: pending[1].chunk_id,
            stable_chunk_id: &pending[1].stable_chunk_id,
            chunk_hash: &pending[1].chunk_hash,
            model_name: "nomic-embed-text",
            model_digest: Some("sha256:fake"),
            vector: &[0.0, 1.0, 0.0, 0.0],
        }],
    )
    .expect("upsert 2");
    drop(partial_dirs_conn);

    let mut full_human_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let human = full_human_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", "__s247_test_disabled__")
        .arg("status")
        .output()
        .expect("run status full");
    assert_eq!(human.status.code(), Some(0));
    let stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(!stdout.contains("Setup needed:"));
    assert!(stdout.contains("2/2 chunks embedded with nomic-embed-text"));
    assert!(stdout.contains("Ready: yes. Local AI is available."));

    let mut json_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let json_out = json_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", "__s247_test_disabled__")
        .args(["status", "--json", "-vvv"])
        .output()
        .expect("run status json -vvv");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("pure json");
    assert_eq!(parsed["ready"], true);
    assert_eq!(parsed["data_dir"]["state"], "AVAILABLE");
    assert_eq!(parsed["setup_steps"], serde_json::json!([]));
    assert_eq!(parsed["knowledge_base"]["documents"]["active"], 2);
    assert_eq!(parsed["knowledge_base"]["documents"]["missing"], 0);
    assert_eq!(parsed["knowledge_base"]["documents"]["disallowed"], 0);
    assert_eq!(parsed["knowledge_base"]["chunks"], 2);
    assert_eq!(parsed["knowledge_base"]["embedded_current"], 2);
    assert_eq!(
        parsed["knowledge_base"]["embedding_model"],
        "nomic-embed-text"
    );
    assert_eq!(parsed["knowledge_base"]["last_run"]["id"], 1);
    assert_eq!(parsed["knowledge_base"]["last_run"]["status"], "COMPLETED");
    assert_eq!(parsed["knowledge_base"]["last_run"]["visited"], 2);
    assert!(parsed["knowledge_base"]["last_run"]["started_at"].is_string());
    assert!(parsed["knowledge_base"]["last_run"]["finished_at"].is_string());
    let stderr = String::from_utf8(json_out.stderr).expect("utf8");
    assert!(
        !stderr.is_empty(),
        "expected debug/trace logs on stderr with -vvv"
    );
}

#[test]
fn status_reports_non_directory_data_dir_as_unavailable() {
    let (mut cmd, dirs) = common::s247();
    let file_path = dirs.data_path().join("not_a_dir");
    std::fs::write(&file_path, "block dir").expect("write file");

    let json_out = cmd
        .env("S247_DATA_DIR", &file_path)
        .args(["status", "--json"])
        .output()
        .expect("run");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("json");
    assert_eq!(parsed["data_dir"]["state"], "UNAVAILABLE");
}

#[test]
fn status_reports_invalid_ollama_server_advice() {
    let server = common::FakeOllama::start_with_handler(|req| {
        let _ = req.respond(tiny_http::Response::from_string("bad").with_status_code(500));
    });
    let (mut cmd, _dirs) = common::s247();
    let out = cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["status", "--json"])
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed["ready"], false);
    let steps = parsed["setup_steps"].as_array().expect("steps");
    assert_eq!(steps.len(), 3);
    assert!(
        steps[0]
            .as_str()
            .expect("str")
            .contains("not a working Ollama server")
    );
    assert_eq!(steps[1], "Download the docs: s247 update");
    assert_eq!(steps[2], "Build the search index: s247 index");
}

#[test]
fn logging_flags_and_s247_log_override_work_on_stderr_only() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest", "llama3.2:latest"]);

    let (mut quiet_cmd, _dirs1) = common::s247();
    let quiet_out = quiet_cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["status", "--json", "-q"])
        .output()
        .expect("run quiet");
    assert_eq!(quiet_out.status.code(), Some(0));
    let _: serde_json::Value = serde_json::from_slice(&quiet_out.stdout).expect("pure json");
    assert!(quiet_out.stderr.is_empty());

    let (mut override_cmd, _dirs2) = common::s247();
    let override_out = override_cmd
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_LOG", "debug")
        .args(["status", "--json", "-q"])
        .output()
        .expect("run override");
    assert_eq!(override_out.status.code(), Some(0));
    let _: serde_json::Value = serde_json::from_slice(&override_out.stdout).expect("pure json");
    let stderr = String::from_utf8(override_out.stderr).expect("utf8");
    assert!(stderr.contains("ollama request completed"));
}
