use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use s247::ollama::{OllamaClient, OllamaEndpoint, OllamaError, Timeouts};
use s247::retrieval::embedder::{
    DOCUMENT_PREFIX, EmbedError, EmbeddingProvider, MAX_EMBED_INPUT_CHARS, OllamaEmbedder,
    QUERY_PREFIX, model_digest,
};

#[derive(Debug, Clone)]
struct CapturedRequest {
    method: String,
    path: String,
    body: String,
}

struct FakeEmbedServer {
    url: String,
    captured: Arc<Mutex<Vec<CapturedRequest>>>,
    stop: Arc<AtomicBool>,
    server: Arc<tiny_http::Server>,
    handle: Option<JoinHandle<()>>,
}

impl FakeEmbedServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&CapturedRequest, tiny_http::Request) + Send + 'static,
    {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("start tiny_http"));
        let addr = server.server_addr().to_ip().expect("tiny_http IP address");
        let url = format!("http://{addr}");
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let server_bg = Arc::clone(&server);
        let captured_bg = Arc::clone(&captured);
        let stop_bg = Arc::clone(&stop);
        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match server_bg.recv_timeout(Duration::from_millis(25)) {
                    Ok(Some(mut req)) => {
                        let mut body = String::new();
                        let _ = req.as_reader().read_to_string(&mut body);
                        let record = CapturedRequest {
                            method: req.method().as_str().to_owned(),
                            path: req.url().to_owned(),
                            body,
                        };
                        captured_bg
                            .lock()
                            .expect("lock captured")
                            .push(record.clone());
                        handler(&record, req);
                    }
                    Ok(None) => {}
                    Err(_) => break,
                }
            }
        });

        Self {
            url,
            captured,
            stop,
            server,
            handle: Some(handle),
        }
    }

    fn url(&self) -> &str {
        &self.url
    }

    fn requests(&self) -> Vec<CapturedRequest> {
        self.captured.lock().expect("lock captured").clone()
    }
}

impl Drop for FakeEmbedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.server.unblock();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn client_for(url: &str) -> OllamaClient {
    let ep = OllamaEndpoint::parse(url).expect("valid loopback endpoint");
    OllamaClient::new(
        &ep,
        Timeouts {
            probe: Duration::from_secs(2),
            request: Duration::from_secs(5),
        },
    )
    .expect("build client")
}

fn json_response(status: u16, body: &str) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    let content_type =
        tiny_http::Header::from_bytes("Content-Type", "application/json").expect("header");
    tiny_http::Response::from_string(body)
        .with_status_code(status)
        .with_header(content_type)
}

#[test]
fn embed_posts_expected_json_to_api_embed_and_parses_vectors() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(
            200,
            r#"{"embeddings":[[1.0,2.5,-0.5],[0.25,-4.0,3.0]]}"#,
        ));
    });
    let client = client_for(server.url());

    let inputs = vec!["first doc".to_owned(), "second doc".to_owned()];
    let vectors = client
        .embed("nomic-embed-text", &inputs)
        .expect("embed succeeds");

    assert_eq!(vectors, vec![vec![1.0, 2.5, -0.5], vec![0.25, -4.0, 3.0]]);

    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/api/embed");
    let parsed: serde_json::Value =
        serde_json::from_str(&requests[0].body).expect("captured JSON body");
    assert_eq!(
        parsed,
        serde_json::json!({
            "model": "nomic-embed-text",
            "input": ["first doc", "second doc"],
            "truncate": false,
            "options": {
                "num_ctx": 2048
            }
        })
    );
}

#[test]
fn embed_uses_request_timeout_not_probe_timeout() {
    let server = FakeEmbedServer::start(|_cap, req| {
        thread::sleep(Duration::from_millis(180));
        let _ = req.respond(json_response(200, r#"{"embeddings":[[0.5,1.5]]}"#));
    });
    let ep = OllamaEndpoint::parse(server.url()).expect("valid endpoint");
    let client = OllamaClient::new(
        &ep,
        Timeouts {
            probe: Duration::from_millis(50),
            request: Duration::from_secs(2),
        },
    )
    .expect("build client");

    let vectors = client
        .embed("nomic-embed-text", &["slow ok".to_owned()])
        .expect("uses request timeout rather than probe timeout");
    assert_eq!(vectors, vec![vec![0.5, 1.5]]);
}

#[test]
fn embed_rejects_empty_inputs_before_sending() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &[])
        .expect_err("empty inputs must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
    assert!(server.requests().is_empty());
}

#[test]
fn embed_rejects_whitespace_only_input_before_sending() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0]]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed(
            "nomic-embed-text",
            &["valid".to_owned(), " \t\n ".to_owned()],
        )
        .expect_err("whitespace input must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
    assert!(server.requests().is_empty());
}

#[test]
fn embed_rejects_non_2xx_http_status() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(503, r#"{"error":"busy"}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("503 must error");
    assert!(matches!(err, OllamaError::Http { status: 503 }));
}

#[test]
fn embed_rejects_3xx_redirect_without_following() {
    let followed = Arc::new(AtomicBool::new(false));
    let followed_bg = Arc::clone(&followed);
    let server = FakeEmbedServer::start(move |cap, req| {
        if cap.path == "/redirected" {
            followed_bg.store(true, Ordering::Relaxed);
            let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0]]}"#));
            return;
        }
        let loc = tiny_http::Header::from_bytes("Location", "/redirected").expect("header");
        let resp = tiny_http::Response::from_string("")
            .with_status_code(302)
            .with_header(loc);
        let _ = req.respond(resp);
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("302 must error");
    assert!(matches!(err, OllamaError::Redirect { status: 302 }));
    assert!(!followed.load(Ordering::Relaxed));
}

#[test]
fn embed_rejects_malformed_json() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, "{not valid json"));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("malformed json must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_missing_embeddings_field() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"model":"nomic-embed-text"}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("missing embeddings field must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_embedding_count_mismatch() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0,2.0]]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["one".to_owned(), "two".to_owned()])
        .expect_err("count mismatch must error");
    assert!(
        matches!(err, OllamaError::InvalidResponse(ref msg) if msg.contains("1") && msg.contains("2")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn embed_rejects_empty_vector() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[]]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("empty vector must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_mismatched_dimensions_within_batch() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0,2.0],[3.0]]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["one".to_owned(), "two".to_owned()])
        .expect_err("dimension mismatch must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_f32_overflow_from_f64() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0,1e40]]}"#));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("f32 overflow must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_value_slightly_above_f32_max() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let over_max = f64::from(f32::MAX) + 1e33;
        let body = format!(r#"{{"embeddings":[[{over_max}]]}}"#);
        let _ = req.respond(json_response(200, &body));
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("value exceeding f32::MAX must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embed_rejects_response_body_over_32_mib() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let oversized = vec![b' '; 32 * 1024 * 1024 + 1];
        let content_type =
            tiny_http::Header::from_bytes("Content-Type", "application/json").expect("header");
        let resp = tiny_http::Response::from_data(oversized)
            .with_status_code(200)
            .with_header(content_type);
        let _ = req.respond(resp);
    });
    let client = client_for(server.url());

    let err = client
        .embed("nomic-embed-text", &["hello".to_owned()])
        .expect_err("body over 32 MiB must error");
    assert!(matches!(err, OllamaError::InvalidResponse(_)));
}

#[test]
fn embedder_prefixes_documents_and_queries_exactly_once() {
    let server = FakeEmbedServer::start(|cap, req| {
        let parsed: serde_json::Value = serde_json::from_str(&cap.body).expect("json");
        let count = parsed["input"].as_array().expect("input array").len();
        let embeddings: Vec<Vec<f32>> = (0..count).map(|i| vec![i as f32 + 1.0, 0.5]).collect();
        let body = serde_json::json!({ "embeddings": embeddings }).to_string();
        let _ = req.respond(json_response(200, &body));
    });
    let client = client_for(server.url());
    let embedder = OllamaEmbedder::new(client, "nomic-embed-text");
    assert_eq!(embedder.model_name(), "nomic-embed-text");

    let doc_vecs = embedder
        .embed_documents(&[
            "plain chunk".to_owned(),
            format!("{DOCUMENT_PREFIX}already prefixed"),
        ])
        .expect("embed_documents");
    assert_eq!(doc_vecs, vec![vec![1.0, 0.5], vec![2.0, 0.5]]);

    let query_vec_plain = embedder
        .embed_query("how to configure alerts")
        .expect("embed_query plain");
    assert_eq!(query_vec_plain, vec![1.0, 0.5]);

    let query_vec_prefixed = embedder
        .embed_query(&format!("{QUERY_PREFIX}already prefixed query"))
        .expect("embed_query prefixed");
    assert_eq!(query_vec_prefixed, vec![1.0, 0.5]);

    let requests = server.requests();
    assert_eq!(requests.len(), 3);

    let req0: serde_json::Value = serde_json::from_str(&requests[0].body).expect("json");
    assert_eq!(
        req0["input"],
        serde_json::json!([
            "search_document: plain chunk",
            "search_document: already prefixed"
        ])
    );

    let req1: serde_json::Value = serde_json::from_str(&requests[1].body).expect("json");
    assert_eq!(
        req1["input"],
        serde_json::json!(["search_query: how to configure alerts"])
    );

    let req2: serde_json::Value = serde_json::from_str(&requests[2].body).expect("json");
    assert_eq!(
        req2["input"],
        serde_json::json!(["search_query: already prefixed query"])
    );
}

#[test]
fn embedder_enforces_2400_char_limit_without_truncating() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0,0.0]]}"#));
    });
    let client = client_for(server.url());
    let embedder = OllamaEmbedder::new(client, "nomic-embed-text");

    let doc_budget = MAX_EMBED_INPUT_CHARS - DOCUMENT_PREFIX.chars().count();
    let exact_doc = "a".repeat(doc_budget);
    assert!(embedder.embed_documents(&[exact_doc]).is_ok());

    let too_long_doc = "é".repeat(doc_budget + 1);
    let err = embedder
        .embed_documents(&["ok".to_owned(), too_long_doc])
        .expect_err("over 2400 chars must fail");
    assert!(matches!(
        err,
        EmbedError::InputTooLong {
            index: 1,
            chars: 2401,
            max: 2400
        }
    ));

    let query_budget = MAX_EMBED_INPUT_CHARS - QUERY_PREFIX.chars().count();
    let too_long_query = "b".repeat(query_budget + 1);
    let err = embedder
        .embed_query(&too_long_query)
        .expect_err("query over 2400 chars must fail");
    assert!(matches!(
        err,
        EmbedError::InputTooLong {
            index: 0,
            chars: 2401,
            max: 2400
        }
    ));

    // Only the valid exact-limit call should have hit the server.
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn embedder_rejects_empty_or_prefix_only_inputs() {
    let server = FakeEmbedServer::start(|_cap, req| {
        let _ = req.respond(json_response(200, r#"{"embeddings":[[1.0]]}"#));
    });
    let client = client_for(server.url());
    let embedder = OllamaEmbedder::new(client, "nomic-embed-text");

    assert!(matches!(
        embedder.embed_documents(&["   ".to_owned()]),
        Err(EmbedError::EmptyInput { index: 0 })
    ));
    assert!(matches!(
        embedder.embed_documents(&[format!("{DOCUMENT_PREFIX}   ")]),
        Err(EmbedError::EmptyInput { index: 0 })
    ));
    assert!(matches!(
        embedder.embed_query(""),
        Err(EmbedError::EmptyInput { index: 0 })
    ));
    assert_eq!(
        embedder.embed_documents(&[]).expect("empty slice ok"),
        Vec::<Vec<f32>>::new()
    );
    assert!(server.requests().is_empty());
}

#[test]
fn model_digest_matches_installed_tag_and_returns_none_when_missing() {
    let server = FakeEmbedServer::start(|cap, req| {
        if cap.path == "/api/tags" {
            let body = r#"{
                "models": [
                    {"name": "nomic-embed-text:latest", "digest": "sha256:nomic-digest-123"},
                    {"name": "llama3.2:1b", "digest": "sha256:llama-1b"},
                    {"name": "empty-digest:latest", "digest": null}
                ]
            }"#;
            let _ = req.respond(json_response(200, body));
        } else {
            let _ = req.respond(json_response(404, r#"{"error":"not found"}"#));
        }
    });
    let client = client_for(server.url());

    assert_eq!(
        model_digest(&client, "nomic-embed-text").expect("digest lookup"),
        Some("sha256:nomic-digest-123".to_owned())
    );
    assert_eq!(
        model_digest(&client, "nomic-embed-text:latest").expect("exact tag"),
        Some("sha256:nomic-digest-123".to_owned())
    );
    assert_eq!(
        model_digest(&client, "llama3.2").expect("untagged does not match 1b"),
        None
    );
    assert_eq!(
        model_digest(&client, "llama3.2:1b").expect("tagged 1b matches"),
        Some("sha256:llama-1b".to_owned())
    );
    assert_eq!(
        model_digest(&client, "empty-digest").expect("null digest"),
        None
    );
    assert_eq!(
        model_digest(&client, "missing-model").expect("missing model"),
        None
    );
}
