//! End-to-end CLI tests for `s247 index` and `s247 search` against an offline fake Ollama.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use s247::crawler::chunk::embedding_input;
use s247::hashing::sha256_hex;
use s247::retrieval::embedder::{DOCUMENT_PREFIX, QUERY_PREFIX};
use s247::services::lock::RunLock;
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
};
use s247::storage::open;
use s247::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

const DIMS: usize = 64;
const FAKE_DIGEST: &str = "sha256:0a109f422b47deadbeef00112233445566778899aabbccddeeff001122334455";

fn bow_embed(raw: &str) -> Vec<f32> {
    let text = raw
        .strip_prefix(DOCUMENT_PREFIX)
        .or_else(|| raw.strip_prefix(QUERY_PREFIX))
        .unwrap_or(raw);
    let mut vec = vec![0.0_f32; DIMS];
    for token in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        let lower = token.to_ascii_lowercase();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in lower.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let idx = (h as usize) % DIMS;
        vec[idx] += 1.0;
    }
    let norm = vec
        .iter()
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v = (f64::from(*v) / norm) as f32;
        }
    } else {
        vec[0] = 1.0;
    }
    vec
}

struct FakeOllamaEmbedServer {
    url: String,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl FakeOllamaEmbedServer {
    fn start(models: &[(&str, &str)]) -> Self {
        let model_entries: Vec<serde_json::Value> = models
            .iter()
            .map(|(name, digest)| {
                serde_json::json!({
                    "name": name,
                    "model": name,
                    "digest": digest
                })
            })
            .collect();
        let tags_body = serde_json::json!({ "models": model_entries }).to_string();

        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind tiny_http"));
        let addr = server.server_addr().to_ip().expect("ip addr");
        let url = format!("http://{addr}");
        let stop = Arc::new(AtomicBool::new(false));

        let server_bg = Arc::clone(&server);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match server_bg.recv_timeout(Duration::from_millis(25)) {
                    Ok(Some(mut req)) => {
                        let path = req.url().to_owned();
                        let (status, body) = match path.as_str() {
                            "/api/version" => (200, r#"{"version":"0.40.21"}"#.to_owned()),
                            "/api/tags" => (200, tags_body.clone()),
                            "/api/embed" => {
                                let mut raw_body = String::new();
                                let _ = req.as_reader().read_to_string(&mut raw_body);
                                let parsed: serde_json::Value =
                                    serde_json::from_str(&raw_body).unwrap_or_default();
                                let inputs =
                                    parsed["input"].as_array().cloned().unwrap_or_default();
                                let embeddings: Vec<Vec<f32>> = inputs
                                    .iter()
                                    .map(|val| bow_embed(val.as_str().unwrap_or_default()))
                                    .collect();
                                (
                                    200,
                                    serde_json::json!({ "embeddings": embeddings }).to_string(),
                                )
                            }
                            _ => (404, r#"{"error":"not found"}"#.to_owned()),
                        };
                        let ct = tiny_http::Header::from_bytes("Content-Type", "application/json")
                            .expect("header");
                        let resp = tiny_http::Response::from_string(body)
                            .with_status_code(status)
                            .with_header(ct);
                        let _ = req.respond(resp);
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });

        Self {
            url,
            stop,
            server,
            handle: Some(handle),
        }
    }

    fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for FakeOllamaEmbedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn seed_corpus(data_dir: &std::path::Path) {
    let conn = open(data_dir.join("s247.db")).expect("open seeded db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    let pages = [
        (
            "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html",
            "Alert settings",
            "Admin > Configuration profiles > Alert settings",
            "Configure alert notification thresholds, escalation delays, and alert settings for monitors.",
            "stable-alert-1",
        ),
        (
            "https://www.site24x7.com/help/server/linux-agent.html",
            "Linux server agent",
            "Linux server agent",
            "Install and upgrade the Site24x7 Linux server monitoring agent on Ubuntu or RHEL.",
            "stable-linux-1",
        ),
    ];

    for (url, title, section_path, content, stable_id) in pages {
        let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
            &conn,
            &PageRecord {
                canonical_url: url,
                title,
                description: None,
                breadcrumbs: None,
                clean_text: content,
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

        let hash = sha256_hex(embedding_input(section_path, content).as_bytes());
        replace_chunks(
            &conn,
            doc_id,
            &[ChunkRecord {
                index: 0,
                heading: Some(title),
                section_path,
                content,
                char_count: u32::try_from(content.chars().count()).expect("len"),
                token_estimate: u32::try_from(content.chars().count().div_ceil(4)).expect("tok"),
                chunk_hash: &hash,
                stable_chunk_id: stable_id,
            }],
        )
        .expect("replace chunks");
    }

    finish_run(
        &conn,
        run_id,
        RunStatus::Completed,
        &RunCounters::default(),
        None,
    )
    .expect("finish_run");
}

#[test]
fn cli_index_and_search_human_and_json_end_to_end() {
    let server = FakeOllamaEmbedServer::start(&[("nomic-embed-text:latest", FAKE_DIGEST)]);
    let (mut search_before_cmd, dirs) = common::s247();
    seed_corpus(&dirs.data_path());

    // 1. Search before index gives exit 1 with kind `not_ready`.
    let before = search_before_cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["--json", "search", "alert settings"])
        .output()
        .expect("search before index");
    assert_eq!(before.status.code(), Some(1));
    let before_json: serde_json::Value = serde_json::from_slice(&before.stdout).expect("json");
    assert_eq!(before_json["error"]["kind"], "not_ready");

    // 2. Dry-run index human output.
    let mut dry_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let dry_out = dry_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args(["index", "--dry-run"])
        .output()
        .expect("dry run index");
    assert_eq!(dry_out.status.code(), Some(0));
    let dry_stdout = String::from_utf8(dry_out.stdout).expect("utf8");
    assert!(dry_stdout.contains("Dry run: nothing was embedded"));
    assert!(dry_stdout.contains("Pending:"));
    assert!(dry_stdout.contains("nomic-embed-text (digest 0a109f422b47)"));

    // 3. Real index in human mode.
    let mut index_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let index_out = index_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args(["index", "--batch-size", "1", "-v"])
        .output()
        .expect("run index");
    assert_eq!(index_out.status.code(), Some(0));
    let index_stdout = String::from_utf8(index_out.stdout).expect("utf8");
    assert!(index_stdout.contains("Index complete"));
    assert!(index_stdout.contains("nomic-embed-text (digest 0a109f422b47)"));
    assert!(index_stdout.contains("2 / 2 (100.0%)"));
    assert!(index_stdout.contains("64"));
    let index_stderr = String::from_utf8(index_out.stderr).expect("utf8");
    assert!(index_stderr.contains("embedding progress"));

    // 4. Re-index in --json mode embeds 0 and skips 2.
    let mut index_json_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let index_json_out = index_json_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args(["--json", "index"])
        .output()
        .expect("run index json");
    assert_eq!(index_json_out.status.code(), Some(0));
    assert!(index_json_out.stderr.is_empty());
    let index_parsed: serde_json::Value =
        serde_json::from_slice(&index_json_out.stdout).expect("index json");
    assert_eq!(index_parsed["model"], "nomic-embed-text");
    assert_eq!(index_parsed["model_digest"], FAKE_DIGEST);
    assert_eq!(index_parsed["dry_run"], false);
    assert_eq!(index_parsed["active_chunks"], 2);
    assert_eq!(index_parsed["pending"], 0);
    assert_eq!(index_parsed["embedded"], 0);
    assert_eq!(index_parsed["skipped"], 2);
    assert_eq!(index_parsed["failed"], 0);
    assert_eq!(index_parsed["coverage"]["current"], 2);
    assert_eq!(index_parsed["coverage"]["total"], 2);
    assert_eq!(index_parsed["dimensions"], serde_json::json!([64]));

    // 5. Search in human mode finds alert-settings first.
    let mut search_human_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let search_human_out = search_human_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args(["search", "alert notification thresholds", "--top-k", "2"])
        .output()
        .expect("search human");
    assert_eq!(search_human_out.status.code(), Some(0));
    let search_stdout = String::from_utf8(search_human_out.stdout).expect("utf8");
    assert!(search_stdout.contains(
        "Search results for \"alert notification thresholds\" (2 results, model nomic-embed-text)"
    ));
    assert!(search_stdout.contains("1. ["));
    assert!(
        search_stdout.contains("Alert settings — Admin > Configuration profiles > Alert settings")
    );
    assert!(search_stdout.contains(
        "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html"
    ));
    // Second result has section_path == title, so title is not duplicated with em dash.
    assert!(!search_stdout.contains("Linux server agent — Linux server agent"));

    // 6. Search in --json mode returns expected schema and first URL.
    let mut search_json_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let search_json_out = search_json_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args([
            "--json",
            "search",
            "alert notification thresholds",
            "--top-k",
            "1",
        ])
        .output()
        .expect("search json");
    assert_eq!(search_json_out.status.code(), Some(0));
    let search_parsed: serde_json::Value =
        serde_json::from_slice(&search_json_out.stdout).expect("search json");
    assert_eq!(search_parsed["query"], "alert notification thresholds");
    assert_eq!(search_parsed["model"], "nomic-embed-text");
    assert_eq!(search_parsed["top_k"], 1);
    assert!(search_parsed["threshold"].is_null());
    let results = search_parsed["results"].as_array().expect("results array");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["rank"], 1);
    assert_eq!(
        results[0]["url"],
        "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html"
    );

    // 7. Search with high threshold prints no-results hint.
    let mut search_empty_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let search_empty_out = search_empty_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .args(["search", "alert", "--threshold", "0.999999"])
        .output()
        .expect("search empty");
    assert_eq!(search_empty_out.status.code(), Some(0));
    let empty_stdout = String::from_utf8(search_empty_out.stdout).expect("utf8");
    assert_eq!(
        empty_stdout,
        "No matching documentation found. Try a lower --threshold.\n"
    );
}

#[test]
fn cli_index_and_search_error_states() {
    // 1. Index with no DB gives exit 1, kind `not_ready`.
    let (mut no_db_index_cmd, _dirs_empty) = common::s247();
    let no_db_index = no_db_index_cmd
        .args(["--json", "index"])
        .output()
        .expect("index no db");
    assert_eq!(no_db_index.status.code(), Some(1));
    let no_db_json: serde_json::Value =
        serde_json::from_slice(&no_db_index.stdout).expect("json error");
    assert_eq!(no_db_json["error"]["kind"], "not_ready");

    // 2. Search with no DB gives exit 1, kind `not_ready`.
    let (mut no_db_search_cmd, _dirs_empty2) = common::s247();
    let no_db_search = no_db_search_cmd
        .args(["--json", "search", "alerts"])
        .output()
        .expect("search no db");
    assert_eq!(no_db_search.status.code(), Some(1));
    let no_db_search_json: serde_json::Value =
        serde_json::from_slice(&no_db_search.stdout).expect("json error");
    assert_eq!(no_db_search_json["error"]["kind"], "not_ready");

    // 3. Model missing from tags gives exit 1, kind `not_ready`, and `ollama pull nomic-embed-text`.
    let server_missing = FakeOllamaEmbedServer::start(&[("llama3.2:latest", "sha256:other")]);
    let (mut missing_cmd, dirs_seeded) = common::s247();
    seed_corpus(&dirs_seeded.data_path());
    let missing_out = missing_cmd
        .env("S247_OLLAMA_URL", server_missing.url())
        .args(["--json", "index"])
        .output()
        .expect("index missing model");
    assert_eq!(missing_out.status.code(), Some(1));
    let missing_json: serde_json::Value =
        serde_json::from_slice(&missing_out.stdout).expect("json error");
    assert_eq!(missing_json["error"]["kind"], "not_ready");
    assert!(
        missing_json["error"]["message"]
            .as_str()
            .expect("message")
            .contains("ollama pull nomic-embed-text")
    );

    // 4. Held RunLock gives exit 1, kind `busy`.
    let lock = RunLock::try_acquire(&dirs_seeded.data_path()).expect("acquire lock");
    let mut busy_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let busy_out = busy_cmd
        .env("S247_CONFIG_DIR", dirs_seeded.config_path())
        .env("S247_DATA_DIR", dirs_seeded.data_path())
        .env("S247_OLLAMA_URL", server_missing.url())
        .args(["--json", "index"])
        .output()
        .expect("index busy");
    assert_eq!(busy_out.status.code(), Some(1));
    let busy_json: serde_json::Value =
        serde_json::from_slice(&busy_out.stdout).expect("json error");
    assert_eq!(busy_json["error"]["kind"], "busy");
    drop(lock);

    // 5. Unreachable Ollama fails normal `index` with kind `ollama`,
    //    while `index --dry-run` continues with `model_digest: null`.
    let mut unreachable_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let unreachable_out = unreachable_cmd
        .env("S247_CONFIG_DIR", dirs_seeded.config_path())
        .env("S247_DATA_DIR", dirs_seeded.data_path())
        .env("S247_OLLAMA_URL", common::closed_port_url())
        .args(["--json", "index"])
        .output()
        .expect("index unreachable");
    assert_eq!(unreachable_out.status.code(), Some(1));
    let unreachable_json: serde_json::Value =
        serde_json::from_slice(&unreachable_out.stdout).expect("json error");
    assert_eq!(unreachable_json["error"]["kind"], "ollama");

    let mut dry_offline_cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let dry_offline_out = dry_offline_cmd
        .env("S247_CONFIG_DIR", dirs_seeded.config_path())
        .env("S247_DATA_DIR", dirs_seeded.data_path())
        .env("S247_OLLAMA_URL", common::closed_port_url())
        .args(["--json", "index", "--dry-run"])
        .output()
        .expect("index dry-run unreachable");
    assert_eq!(dry_offline_out.status.code(), Some(0));
    let dry_offline_json: serde_json::Value =
        serde_json::from_slice(&dry_offline_out.stdout).expect("json dry-run");
    assert_eq!(dry_offline_json["dry_run"], true);
    assert!(dry_offline_json["model_digest"].is_null());
    assert_eq!(dry_offline_json["pending"], 2);
}
