//! Offline end-to-end CLI tests for Claude CLI routing, `--local-only`, FTS5 fallback,
//! bare `s247` shell mode, and `s247 mcp` stdio JSON-RPC server.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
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

fn seed_corpus(data_dir: &Path, with_embeddings: bool) {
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
            "https://www.site24x7.com/help/admin/adding-a-monitor/remote-installation-using-SSH.html",
            "Remote Installation of Linux Servers using SSH",
            "Admin > Remote SSH",
            "Install the Site24x7 Linux server agent remotely over SSH using servers.txt.",
            "stable-ssh-1",
        ),
    ];

    for (url, title, section_path, content, stable_id) in pages {
        let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
            &conn,
            &PageRecord {
                canonical_url: url,
                title,
                description: Some("Help documentation page"),
                breadcrumbs: Some("Help"),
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

    if with_embeddings {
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

fn write_mock_claude(
    dir: &Path,
    name: &str,
    stream_lines: &[&str],
    exit_code: i32,
    marker_path: &Path,
) -> PathBuf {
    let payload_path = dir.join(format!("{name}.ndjson"));
    fs::write(&payload_path, stream_lines.join("\n") + "\n").expect("write stream payload");

    #[cfg(windows)]
    {
        let script = dir.join(format!("{name}.cmd"));
        let body = format!(
            "@echo off\r\nmore > NUL\r\necho called > \"{}\"\r\ntype \"{}\"\r\nexit /b {}\r\n",
            marker_path.display(),
            payload_path.display(),
            exit_code
        );
        fs::write(&script, body).expect("write mock cmd");
        script
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join(format!("{name}.sh"));
        let body = format!(
            "#!/bin/sh\ncat >/dev/null\necho called > \"{}\"\ncat \"{}\"\nexit {}\n",
            marker_path.display(),
            payload_path.display(),
            exit_code
        );
        fs::write(&script, body).expect("write mock sh");
        let mut perms = fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).expect("chmod");
        script
    }
}

#[test]
fn auto_prefers_claude_cli_falls_back_silently_and_honors_local_only() {
    let ollama_lines = vec![
        serde_json::json!({
            "message": { "role": "assistant", "content": "Ollama alert answer [1]." },
            "done": false
        }),
        serde_json::json!({
            "done": true,
            "done_reason": "stop",
            "eval_count": 10
        }),
    ];
    let server = FakeOllamaChatServer::start(
        &[
            ("nomic-embed-text:latest", "sha256:embed"),
            ("llama3.2:latest", "sha256:chat"),
        ],
        ollama_lines,
    );

    let (_unused, dirs) = common::s247();
    seed_corpus(&dirs.data_path(), true);
    fs::write(
        dirs.config_path().join("config.toml"),
        "[retrieval]\nmin_score = 0.4\n",
    )
    .expect("write config");

    let mock_dir = tempfile::tempdir().expect("mock dir");
    let ok_marker = mock_dir.path().join("ok.marker");
    let ok_claude = write_mock_claude(
        mock_dir.path(),
        "claude_ok",
        &[
            r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Claude alert answer [1, 99]. See https://evil.example/bad"}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Claude alert answer [1, 99]. See https://evil.example/bad","usage":{"output_tokens":15}}"#,
        ],
        0,
        &ok_marker,
    );

    // 1. Default `auto` mode uses Claude CLI, honors honest metadata, and skips Ollama chat.
    let (mut auto_cmd, _) = common::s247();
    let auto_out = auto_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &ok_claude)
        .args(["ask", "Configure alert settings"])
        .output()
        .expect("run auto ask");
    assert_eq!(auto_out.status.code(), Some(0));
    assert!(auto_out.stderr.is_empty());
    let stdout = String::from_utf8(auto_out.stdout).expect("utf8");
    assert!(stdout.contains("Claude alert answer [1]. See (link removed)"));
    assert!(stdout.contains("AI inference: Claude Code (claude-opus-5-5)"));
    assert!(stdout.contains(
        "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html"
    ));
    assert!(ok_marker.exists());
    assert_eq!(server.chat_requests().len(), 0);

    // 2. `--local-only` completely disables Claude CLI and routes to local Ollama.
    let _ = fs::remove_file(&ok_marker);
    let (mut local_cmd, _) = common::s247();
    let local_out = local_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &ok_claude)
        .args(["--local-only", "--json", "ask", "Configure alert settings"])
        .output()
        .expect("run local-only ask");
    assert_eq!(local_out.status.code(), Some(0));
    assert!(
        !ok_marker.exists(),
        "--local-only must never invoke Claude CLI"
    );
    let local_json: serde_json::Value = serde_json::from_slice(&local_out.stdout).expect("json");
    assert_eq!(local_json["inference"], "local_ollama");
    assert_eq!(local_json["model"], "llama3.2");
    assert_eq!(local_json["answer"], "Ollama alert answer [1].");
    assert_eq!(server.chat_requests().len(), 1);

    // 3. `S247_LOCAL_ONLY=true` also forces local Ollama.
    let (mut env_local_cmd, _) = common::s247();
    let env_local_out = env_local_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &ok_claude)
        .env("S247_LOCAL_ONLY", "true")
        .args(["--json", "ask", "Configure alert settings"])
        .output()
        .expect("run env local-only ask");
    assert_eq!(env_local_out.status.code(), Some(0));
    assert!(!ok_marker.exists());
    let env_local_json: serde_json::Value =
        serde_json::from_slice(&env_local_out.stdout).expect("json");
    assert_eq!(env_local_json["inference"], "local_ollama");
    assert_eq!(server.chat_requests().len(), 2);

    // 4. Failing Claude CLI in `auto` mode silently falls back to local Ollama with zero stderr noise.
    let fail_marker = mock_dir.path().join("fail.marker");
    let fail_claude = write_mock_claude(
        mock_dir.path(),
        "claude_fail",
        &[r#"{"type":"result","subtype":"error","is_error":true,"result":"not logged in"}"#],
        1,
        &fail_marker,
    );
    let (mut fb_cmd, _) = common::s247();
    let fb_out = fb_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &fail_claude)
        .args(["ask", "Configure alert settings"])
        .output()
        .expect("run fallback ask");
    assert_eq!(fb_out.status.code(), Some(0));
    assert!(
        fb_out.stderr.is_empty(),
        "fallback must stay silent on stderr: {}",
        String::from_utf8_lossy(&fb_out.stderr)
    );
    assert!(fail_marker.exists());
    let fb_stdout = String::from_utf8(fb_out.stdout).expect("utf8");
    assert!(fb_stdout.contains("Ollama alert answer [1]."));
    assert!(fb_stdout.contains("AI inference: Local Ollama (llama3.2)"));
    assert_eq!(server.chat_requests().len(), 3);

    // 5. Explicit `S247_LLM_BACKEND=claude` fails cleanly instead of silently falling back.
    let (mut strict_claude_cmd, _) = common::s247();
    let strict_out = strict_claude_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &fail_claude)
        .env("S247_LLM_BACKEND", "claude")
        .args(["--json", "ask", "Configure alert settings"])
        .output()
        .expect("run strict claude");
    assert_eq!(strict_out.status.code(), Some(1));
    let strict_json: serde_json::Value = serde_json::from_slice(&strict_out.stdout).expect("json");
    assert_eq!(strict_json["error"]["kind"], "claude");
    assert_eq!(server.chat_requests().len(), 3);

    // 6. Abstention skips BOTH Claude and Ollama.
    let _ = fs::remove_file(&ok_marker);
    let (mut abstain_cmd, _) = common::s247();
    let abstain_out = abstain_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_OLLAMA_URL", server.url())
        .env("S247_CLAUDE_CMD", &ok_claude)
        .args(["--json", "ask", "What is the capital of France?"])
        .output()
        .expect("run abstain");
    assert_eq!(abstain_out.status.code(), Some(0));
    assert!(!ok_marker.exists(), "abstention must skip Claude CLI");
    assert_eq!(server.chat_requests().len(), 3);
    let abstain_json: serde_json::Value =
        serde_json::from_slice(&abstain_out.stdout).expect("json");
    assert_eq!(abstain_json["response_type"], "insufficient_documentation");
}

#[test]
fn fts5_fallback_works_with_zero_ollama_for_search_ask_and_mcp() {
    let (_unused, dirs) = common::s247();
    seed_corpus(&dirs.data_path(), false);

    // 1. `s247 search` falls back seamlessly to FTS5 when Ollama is offline.
    let (mut search_cmd, _) = common::s247();
    let search_out = search_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .args(["--json", "search", "Linux SSH"])
        .output()
        .expect("run fts5 search");
    assert_eq!(search_out.status.code(), Some(0));
    let search_json: serde_json::Value = serde_json::from_slice(&search_out.stdout).expect("json");
    assert_eq!(search_json["retrieval_mode"], "fts5");
    assert_eq!(search_json["model"], "fts5");
    assert!(
        search_json["results"][0]["url"]
            .as_str()
            .expect("url")
            .contains("remote-installation-using-SSH.html")
    );

    // 2. `s247 ask` works with zero Ollama when Claude CLI is available (FTS5 + Claude CLI).
    let mock_dir = tempfile::tempdir().expect("mock dir");
    let marker = mock_dir.path().join("fts_ask.marker");
    let ok_claude = write_mock_claude(
        mock_dir.path(),
        "claude_fts",
        &[
            r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Use servers.txt for SSH install [1]."}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"Use servers.txt for SSH install [1]."}"#,
        ],
        0,
        &marker,
    );
    let (mut ask_cmd, _) = common::s247();
    let ask_out = ask_cmd
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .env("S247_CLAUDE_CMD", &ok_claude)
        .args([
            "--json",
            "ask",
            "How do I install the Linux agent over SSH?",
        ])
        .output()
        .expect("run fts ask");
    assert_eq!(ask_out.status.code(), Some(0));
    let ask_json: serde_json::Value = serde_json::from_slice(&ask_out.stdout).expect("json");
    assert_eq!(ask_json["response_type"], "documentation_grounded");
    assert_eq!(ask_json["inference"], "claude_cli");
    assert!(
        ask_json["sources"][0]["url"]
            .as_str()
            .expect("url")
            .contains("remote-installation-using-SSH.html")
    );

    // 3. `s247 mcp` stdio JSON-RPC works end-to-end with zero Ollama and clean stdout.
    let (mut mcp_base, _) = common::s247();
    let mut mcp_child = mcp_base
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mcp");

    let rpc = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"s247_search","arguments":{"query":"alert thresholds"}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"s247_get_doc","arguments":{"id":2}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"s247_status","arguments":{}}}"#,
        "\n"
    );
    mcp_child
        .stdin
        .take()
        .expect("stdin")
        .write_all(rpc.as_bytes())
        .expect("write rpc");
    let mcp_out = mcp_child.wait_with_output().expect("wait mcp");
    assert_eq!(mcp_out.status.code(), Some(0));
    let mcp_stdout = String::from_utf8(mcp_out.stdout).expect("utf8");
    let lines: Vec<&str> = mcp_stdout.lines().collect();
    assert_eq!(lines.len(), 5, "unexpected mcp lines:\n{mcp_stdout}");
    for line in lines {
        let parsed: serde_json::Value = serde_json::from_str(line).expect("valid JSON-RPC line");
        assert_eq!(parsed["jsonrpc"], "2.0");
    }

    // 4. Bare `s247` interactive shell runs slash commands cleanly.
    let (mut shell_base, _) = common::s247();
    let mut shell_child = shell_base
        .env("S247_CONFIG_DIR", dirs.config_path())
        .env("S247_DATA_DIR", dirs.data_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn shell");
    shell_child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"/status\n/docs list\n/docs show 1\n/search Linux SSH\n/config\n/exit\n")
        .expect("write shell");
    let shell_out = shell_child.wait_with_output().expect("wait shell");
    assert_eq!(shell_out.status.code(), Some(0));
    let shell_stdout = String::from_utf8(shell_out.stdout).expect("utf8");
    assert!(shell_stdout.contains("Knowledge base"));
    assert!(shell_stdout.contains("Remote Installation of Linux Servers using SSH"));
    assert!(shell_stdout.contains("fts5 keyword fallback"));
}
