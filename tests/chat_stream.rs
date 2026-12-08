use std::io::{self, Cursor, Read};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use s247::ollama::chat::{ChatMessage, ChatOptions, ChatOutcome, ChatRequest, Role};
use s247::ollama::{OllamaClient, OllamaEndpoint, OllamaError, Timeouts};
use serde_json::json;

struct FakeChatServer {
    url: String,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl FakeChatServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(tiny_http::Request) + Send + 'static,
    {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind 127.0.0.1:0"));
        let addr = server.server_addr().to_ip().expect("server ip");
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

    fn client(&self, timeouts: Timeouts) -> OllamaClient {
        let endpoint = OllamaEndpoint::parse(&self.url).expect("valid loopback url");
        OllamaClient::new(&endpoint, timeouts).expect("build client")
    }
}

impl Drop for FakeChatServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn default_timeouts() -> Timeouts {
    Timeouts {
        probe: Duration::from_secs(2),
        request: Duration::from_secs(5),
    }
}

fn sample_request() -> ChatRequest {
    ChatRequest {
        model: "qwen3.5:4b".to_owned(),
        messages: vec![
            ChatMessage {
                role: Role::System,
                content: "Be concise.".to_owned(),
            },
            ChatMessage {
                role: Role::User,
                content: "How do alerts work?".to_owned(),
            },
        ],
        options: ChatOptions::default(),
    }
}

fn respond_ndjson(req: tiny_http::Request, body: String) {
    let ct = tiny_http::Header::from_bytes("Content-Type", "application/x-ndjson").expect("header");
    let resp = tiny_http::Response::from_string(body)
        .with_status_code(200)
        .with_header(ct);
    let _ = req.respond(resp);
}

#[test]
fn chat_stream_verifies_request_body_ignores_thinking_and_stops_at_done() {
    let server = FakeChatServer::start(|mut req| {
        assert_eq!(req.method().as_str(), "POST");
        assert_eq!(req.url(), "/api/chat");

        let mut body = String::new();
        req.as_reader()
            .read_to_string(&mut body)
            .expect("read body");
        let parsed: serde_json::Value = serde_json::from_str(&body).expect("parse request json");
        assert_eq!(
            parsed,
            json!({
                "model": "qwen3.5:4b",
                "messages": [
                    {"role": "system", "content": "Be concise."},
                    {"role": "user", "content": "How do alerts work?"}
                ],
                "stream": true,
                "think": false,
                "options": {
                    "num_ctx": 8192,
                    "temperature": 0.2
                }
            })
        );

        let stream = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"thinking\":\"private chain of thought\"},\"done\":false}\n",
            "\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"Hello\",\"thinking\":\"ignored\"},\"unknown_field\":123,\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\" world\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"eval_count\":42,\"eval_duration\":123456}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"SHOULD NOT APPEAR\"},\"done\":false}\n"
        );
        respond_ndjson(req, stream.to_owned());
    });

    let client = server.client(default_timeouts());
    let mut deltas = Vec::new();
    let outcome = client
        .chat_stream(&sample_request(), &mut |delta| {
            deltas.push(delta.to_owned());
            Ok(())
        })
        .expect("chat_stream succeeds");

    assert_eq!(deltas, vec!["Hello", " world"]);
    assert_eq!(
        outcome,
        ChatOutcome {
            eval_count: Some(42),
            eval_duration: Some(123456),
            done_reason: Some("stop".to_owned()),
        }
    );
}

#[test]
fn chat_stream_handles_done_without_optional_fields() {
    let server = FakeChatServer::start(|req| {
        respond_ndjson(
            req,
            "{\"message\":{\"content\":\"ok\"},\"done\":true}\n".to_owned(),
        );
    });

    let client = server.client(default_timeouts());
    let mut out = String::new();
    let outcome = client
        .chat_stream(&sample_request(), &mut |d| {
            out.push_str(d);
            Ok(())
        })
        .expect("chat_stream succeeds");

    assert_eq!(out, "ok");
    assert_eq!(outcome, ChatOutcome::default());
}

#[test]
fn chat_stream_error_line_returns_server_error() {
    let server = FakeChatServer::start(|req| {
        let body = concat!(
            "{\"message\":{\"content\":\"part\"},\"done\":false}\n",
            "{\"error\":\"model unloaded\"}\n"
        );
        respond_ndjson(req, body.to_owned());
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Server error");
    assert!(
        matches!(err, OllamaError::Server(ref msg) if msg == "model unloaded"),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_eof_before_done_fails() {
    let server = FakeChatServer::start(|req| {
        respond_ndjson(
            req,
            "{\"message\":{\"content\":\"partial\"},\"done\":false}\n".to_owned(),
        );
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected InvalidResponse on early EOF");
    assert!(
        matches!(err, OllamaError::InvalidResponse(_)),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_single_line_over_1mib_fails() {
    let server = FakeChatServer::start(|req| {
        let huge = "a".repeat(1024 * 1024 + 64);
        let body = format!("{{\"message\":{{\"content\":\"{huge}\"}},\"done\":false}}\n");
        respond_ndjson(req, body);
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected line limit failure");
    assert!(
        matches!(err, OllamaError::InvalidResponse(_)),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_total_over_16mib_fails() {
    struct RepeatingLines {
        line: Vec<u8>,
        offset: usize,
        remaining_lines: usize,
    }

    impl Read for RepeatingLines {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            while self.offset >= self.line.len() {
                if self.remaining_lines == 0 {
                    return Ok(0);
                }
                self.remaining_lines -= 1;
                self.offset = 0;
            }
            let n = (self.line.len() - self.offset).min(buf.len());
            buf[..n].copy_from_slice(&self.line[self.offset..self.offset + n]);
            self.offset += n;
            Ok(n)
        }
    }

    let server = FakeChatServer::start(|req| {
        // Each line is ~900 KiB (< 1 MiB), 20 lines total ~18 MiB (> 16 MiB).
        let payload = "x".repeat(900 * 1024);
        let line =
            format!("{{\"message\":{{\"content\":\"{payload}\"}},\"done\":false}}\n").into_bytes();
        let total_len = line.len() * 20;
        let reader = RepeatingLines {
            offset: line.len(),
            line,
            remaining_lines: 20,
        };
        let ct =
            tiny_http::Header::from_bytes("Content-Type", "application/x-ndjson").expect("header");
        let resp = tiny_http::Response::new(
            tiny_http::StatusCode(200),
            vec![ct],
            reader,
            Some(total_len),
            None,
        );
        let _ = req.respond(resp);
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected total stream limit failure");
    assert!(
        matches!(err, OllamaError::InvalidResponse(_)),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_does_not_follow_redirects() {
    let server = FakeChatServer::start(|req| {
        let loc =
            tiny_http::Header::from_bytes("Location", "http://127.0.0.1:9/other").expect("hdr");
        let resp = tiny_http::Response::from_string("redirect")
            .with_status_code(302)
            .with_header(loc);
        let _ = req.respond(resp);
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Redirect");
    assert!(
        matches!(err, OllamaError::Redirect { status: 302 }),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_non_2xx_json_error_returns_server_error() {
    let server = FakeChatServer::start(|req| {
        let ct = tiny_http::Header::from_bytes("Content-Type", "application/json").expect("hdr");
        let resp = tiny_http::Response::from_string(r#"{"error":"model 'missing' not found"}"#)
            .with_status_code(404)
            .with_header(ct);
        let _ = req.respond(resp);
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Server");
    assert!(
        matches!(err, OllamaError::Server(ref msg) if msg == "model 'missing' not found"),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_non_2xx_plain_or_oversized_error_returns_http_status() {
    let plain_server = FakeChatServer::start(|req| {
        let resp = tiny_http::Response::from_string("internal error").with_status_code(500);
        let _ = req.respond(resp);
    });
    let err = plain_server
        .client(default_timeouts())
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Http 500");
    assert!(
        matches!(err, OllamaError::Http { status: 500 }),
        "got {err:?}"
    );

    let oversized_server = FakeChatServer::start(|req| {
        let big = "e".repeat(65 * 1024);
        let body = format!(r#"{{"error":"{big}"}}"#);
        let len = body.len();
        let resp = tiny_http::Response::new(
            tiny_http::StatusCode(502),
            Vec::new(),
            Cursor::new(body.into_bytes()),
            Some(len),
            None,
        );
        let _ = req.respond(resp);
    });
    let err = oversized_server
        .client(default_timeouts())
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Http 502");
    assert!(
        matches!(err, OllamaError::Http { status: 502 }),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_propagates_on_delta_io_error_as_output_error() {
    let server = FakeChatServer::start(|req| {
        respond_ndjson(
            req,
            "{\"message\":{\"content\":\"hello\"},\"done\":true}\n".to_owned(),
        );
    });

    let client = server.client(default_timeouts());
    let err = client
        .chat_stream(&sample_request(), &mut |_| {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"))
        })
        .expect_err("expected Output error");
    assert!(
        matches!(err, OllamaError::Output(ref io_err) if io_err.kind() == io::ErrorKind::BrokenPipe),
        "got {err:?}"
    );
}

#[test]
fn chat_stream_request_timeout_maps_to_unreachable() {
    let server = FakeChatServer::start(|req| {
        thread::sleep(Duration::from_millis(450));
        respond_ndjson(req, "{\"done\":true}\n".to_owned());
    });

    let client = server.client(Timeouts {
        probe: Duration::from_secs(2),
        request: Duration::from_millis(120),
    });
    let err = client
        .chat_stream(&sample_request(), &mut |_| Ok(()))
        .expect_err("expected Unreachable on timeout");
    assert!(matches!(err, OllamaError::Unreachable(_)), "got {err:?}");
}
