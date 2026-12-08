//! End-to-end CLI tests for `s247 chat` against an offline fake Ollama.

mod common;

use std::io::Write;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use s247::crawler::chunk::embedding_input;
use s247::hashing::sha256_hex;
use s247::retrieval::embedder::{DOCUMENT_PREFIX, QUERY_PREFIX};
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
};
use s247::storage::embeddings::{EmbeddingRow, pending_chunks, upsert_embeddings};
use s247::storage::open;
use s247::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

const DIMS: usize = 64;
const EMBED_MODEL: &str = "nomic-embed-text";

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

struct FakeOllamaChatServer {
    url: String,
    recorded_chat_requests: Arc<Mutex<Vec<serde_json::Value>>>,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl FakeOllamaChatServer {
    fn start(models: &[(&str, &str)], chat_lines: Vec<serde_json::Value>) -> Self {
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
        let ndjson_body = chat_lines
            .iter()
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";

        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind tiny_http"));
        let addr = server.server_addr().to_ip().expect("ip addr");
        let url = format!("http://{addr}");
        let stop = Arc::new(AtomicBool::new(false));
        let recorded_chat_requests = Arc::new(Mutex::new(Vec::new()));

        let server_bg = Arc::clone(&server);
        let stop_bg = Arc::clone(&stop);
        let recorded_bg = Arc::clone(&recorded_chat_requests);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match server_bg.recv_timeout(Duration::from_millis(25)) {
                    Ok(Some(mut req)) => {
                        let path = req.url().to_owned();
                        let (status, content_type, body) = match path.as_str() {
                            "/api/version" => (
                                200,
                                "application/json",
                                r#"{"version":"0.40.21"}"#.to_owned(),
                            ),
                            "/api/tags" => (200, "application/json", tags_body.clone()),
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
                                    "application/json",
                                    serde_json::json!({ "embeddings": embeddings }).to_string(),
                                )
                            }
                            "/api/chat" => {
                                let mut raw_body = String::new();
                                let _ = req.as_reader().read_to_string(&mut raw_body);
                                if let Ok(parsed) =
                                    serde_json::from_str::<serde_json::Value>(&raw_body)
                                {
                                    recorded_bg.lock().expect("lock").push(parsed);
                                }
                                (200, "application/x-ndjson", ndjson_body.clone())
                            }
                            _ => (
                                404,
                                "application/json",
                                r#"{"error":"not found"}"#.to_owned(),
                            ),
                        };
                        let ct = tiny_http::Header::from_bytes("Content-Type", content_type)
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
            recorded_chat_requests,
            stop,
            server,
            handle: Some(handle),
        }
    }

    fn url(&self) -> &str {
        &self.url
    }

    fn chat_requests(&self) -> Vec<serde_json::Value> {
        self.recorded_chat_requests.lock().expect("lock").clone()
    }
}

impl Drop for FakeOllamaChatServer {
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
            "Configure alert settings and notification thresholds for monitors.",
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

        let input = embedding_input(section_path, content);
        let hash = sha256_hex(input.as_bytes());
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

    let pending = pending_chunks(&conn, EMBED_MODEL, None, true).expect("pending chunks");
    let vectors: Vec<Vec<f32>> = pending
        .iter()
        .map(|p| {
            let input = embedding_input(&p.section_path, &p.content);
            bow_embed(&format!("{DOCUMENT_PREFIX}{input}"))
        })
        .collect();
    let rows: Vec<EmbeddingRow<'_>> = pending
        .iter()
        .zip(vectors.iter())
        .map(|(p, vector)| EmbeddingRow {
            chunk_id: p.chunk_id,
            stable_chunk_id: &p.stable_chunk_id,
            chunk_hash: &p.chunk_hash,
            model_name: EMBED_MODEL,
            model_digest: Some("sha256:embed"),
            vector,
        })
        .collect();
    upsert_embeddings(&conn, &rows).expect("upsert embeddings");

    finish_run(
        &conn,
        run_id,
        RunStatus::Completed,
        &RunCounters::default(),
        None,
    )
    .expect("finish_run");
}

fn run_chat_with_stdin(
    dirs: &common::TempDirs,
    ollama_url: &str,
    args: &[&str],
    stdin_text: &str,
) -> std::process::Output {
    // The fake embeddings score below the calibrated default (0.70), so lower it here.
    std::fs::write(
        dirs.config_path().join("config.toml"),
        "[retrieval]\nmin_score = 0.5\n",
    )
    .expect("write config");
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_s247"));
    let mut child = cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", ollama_url)
        .env("S247_CLAUDE_CMD", "__s247_test_disabled__")
        .env_remove("S247_LOG")
        .env_remove("S247_CHAT_MODEL")
        .env_remove("S247_EMBEDDING_MODEL")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn chat");

    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin_text.as_bytes())
        .expect("write stdin");

    child.wait_with_output().expect("wait chat")
}

#[test]
fn cli_chat_human_json_and_eof_end_to_end() {
    let chat_stream = vec![
        serde_json::json!({
            "message": {
                "role": "assistant",
                "content": "Open Alert settings [1]."
            },
            "done": false
        }),
        serde_json::json!({
            "done": true,
            "done_reason": "stop",
            "eval_count": 12
        }),
    ];
    let server = FakeOllamaChatServer::start(
        &[
            ("nomic-embed-text:latest", "sha256:embed"),
            ("llama3.2:latest", "sha256:chat"),
        ],
        chat_stream,
    );

    let (_unused_cmd, dirs) = common::s247();
    seed_corpus(&dirs.data_path());

    // 1. Human mode with piped stdin (non-interactive) + /exit.
    let human = run_chat_with_stdin(
        &dirs,
        server.url(),
        &["chat"],
        "Configure alert settings\n/exit\n",
    );
    assert_eq!(human.status.code(), Some(0));
    let human_stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(!human_stdout.contains("s247> "));
    assert!(human_stdout.contains("S247 — Documentation Assistant"));
    assert!(human_stdout.contains("Open Alert settings [1]."));
    assert!(human_stdout.contains("Response type: Documentation-grounded"));

    // 2. `--json` mode emits NDJSON lines for Ask and /explain.
    let json_out = run_chat_with_stdin(
        &dirs,
        server.url(),
        &["--json", "chat"],
        "Configure alert settings\n/explain Alert settings\n/exit\n",
    );
    assert_eq!(json_out.status.code(), Some(0));
    assert!(json_out.stderr.is_empty());
    let json_stdout = String::from_utf8(json_out.stdout).expect("utf8");
    let lines: Vec<&str> = json_stdout.lines().collect();
    assert_eq!(lines.len(), 2);
    let p0: serde_json::Value = serde_json::from_str(lines[0]).expect("line 0");
    assert_eq!(p0["mode"], "ask");
    assert_eq!(p0["answer"], "Open Alert settings [1].");
    let p1: serde_json::Value = serde_json::from_str(lines[1]).expect("line 1");
    assert_eq!(p1["mode"], "explain");
    assert_eq!(p1["question"], "Alert settings");

    // 3. EOF without /exit ends cleanly with exit 0.
    let eof_out = run_chat_with_stdin(&dirs, server.url(), &["chat"], "");
    assert_eq!(eof_out.status.code(), Some(0));
    assert!(eof_out.stdout.is_empty());
    assert!(eof_out.stderr.is_empty());

    assert_eq!(server.chat_requests().len(), 3);
}

#[test]
fn cli_chat_no_db_returns_not_ready() {
    let (mut cmd, _dirs) = common::s247();
    let out = cmd
        .args(["--json", "chat"])
        .stdin(Stdio::null())
        .output()
        .expect("run chat no db");
    assert_eq!(out.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json error");
    assert_eq!(parsed["error"]["kind"], "not_ready");
}
