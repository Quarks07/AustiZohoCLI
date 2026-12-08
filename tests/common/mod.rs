#![allow(dead_code)]

use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tempfile::TempDir;

/// Temporary config and data directories isolated per test.
pub struct TempDirs {
    pub config: TempDir,
    pub data: TempDir,
}

impl TempDirs {
    pub fn config_path(&self) -> PathBuf {
        self.config.path().to_path_buf()
    }

    pub fn data_path(&self) -> PathBuf {
        self.data.path().to_path_buf()
    }
}

/// Returns a loopback URL bound to a port that is immediately closed.
pub fn closed_port_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().expect("local addr").port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

/// Builds a `s247` CLI command with isolated temp dirs, closed Ollama URL, and clean `S247_*` env.
pub fn s247() -> (Command, TempDirs) {
    let dirs = TempDirs {
        config: tempfile::tempdir().expect("temp config dir"),
        data: tempfile::tempdir().expect("temp data dir"),
    };
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_s247"));
    cmd.env("S247_CONFIG_DIR", dirs.config.path())
        .env("S247_DATA_DIR", dirs.data.path())
        .env("S247_OLLAMA_URL", closed_port_url())
        .env("S247_CLAUDE_CMD", "__s247_test_disabled__")
        .env_remove("S247_LOG")
        .env_remove("S247_CHAT_MODEL")
        .env_remove("S247_EMBEDDING_MODEL")
        .env_remove("S247_LLM_BACKEND")
        .env_remove("S247_LOCAL_ONLY")
        .env_remove("S247_CLAUDE_MODEL");
    (cmd, dirs)
}

/// Local `tiny_http` stub server mimicking Ollama `/api/version` and `/api/tags`.
pub struct FakeOllama {
    url: String,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl FakeOllama {
    /// Starts a fake Ollama server serving `/api/version` and `/api/tags` with `models`.
    pub fn start(models: &[&str]) -> Self {
        let model_entries: Vec<serde_json::Value> = models
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name,
                    "model": name,
                    "digest": format!("sha256:fake-{name}")
                })
            })
            .collect();
        let tags_body = serde_json::json!({ "models": model_entries }).to_string();

        Self::start_with_handler(move |req| {
            let url = req.url().to_owned();
            let (status, body) = match url.as_str() {
                "/api/version" => (200, r#"{"version":"0.40.21"}"#.to_owned()),
                "/api/tags" => (200, tags_body.clone()),
                _ => (404, r#"{"error":"not found"}"#.to_owned()),
            };
            let content_type =
                tiny_http::Header::from_bytes("Content-Type", "application/json").expect("header");
            let resp = tiny_http::Response::from_string(body)
                .with_status_code(status)
                .with_header(content_type);
            let _ = req.respond(resp);
        })
    }

    /// Starts a fake HTTP server with a custom request handler.
    pub fn start_with_handler<F>(handler: F) -> Self
    where
        F: Fn(tiny_http::Request) + Send + 'static,
    {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("start tiny_http"));
        let addr = server.server_addr().to_ip().expect("tiny_http IP address");
        let url = format!("http://{addr}");
        let stop = Arc::new(AtomicBool::new(false));

        let server_bg = Arc::clone(&server);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match server_bg.recv_timeout(Duration::from_millis(25)) {
                    Ok(Some(req)) => handler(req),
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

    pub fn url(&self) -> &str {
        &self.url
    }
}

impl Drop for FakeOllama {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
