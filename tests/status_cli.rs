mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use s247::ollama::{OllamaClient, OllamaEndpoint, OllamaError, Timeouts};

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
        serde_json::json!(["Download the chat model: ollama pull llama3.2"])
    );
}

#[test]
fn status_ready_with_both_models_human_and_json() {
    let server = common::FakeOllama::start(&["nomic-embed-text:latest", "llama3.2:latest"]);

    let (mut cmd, _dirs) = common::s247();
    let human = cmd
        .env("S247_OLLAMA_URL", server.url())
        .arg("status")
        .output()
        .expect("run status");
    assert_eq!(human.status.code(), Some(0));
    let stdout = String::from_utf8(human.stdout).expect("utf8");
    assert!(!stdout.contains("Setup needed:"));
    assert!(stdout.contains("Ready: yes. Local AI is available."));

    let (mut json_cmd, _dirs2) = common::s247();
    let json_out = json_cmd
        .env("S247_OLLAMA_URL", server.url())
        .args(["status", "--json", "-vvv"])
        .output()
        .expect("run status json -vvv");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("pure json");
    assert_eq!(parsed["ready"], true);
    assert_eq!(parsed["data_dir"]["state"], "AVAILABLE");
    assert_eq!(parsed["setup_steps"], serde_json::json!([]));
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
    assert_eq!(steps.len(), 1);
    assert!(
        steps[0]
            .as_str()
            .expect("str")
            .contains("not a working Ollama server")
    );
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
