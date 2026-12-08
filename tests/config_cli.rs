mod common;

use std::fs;

#[test]
fn config_show_human_and_json_defaults() {
    let (mut cmd, dirs) = common::s247();
    cmd.env_remove("S247_OLLAMA_URL").arg("config").arg("show");
    let out = cmd.output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).expect("utf8");
    assert!(stdout.contains("not found, using defaults"));
    assert!(stdout.contains("ollama.base_url = \"http://127.0.0.1:11434\"  (default)"));
    assert!(stdout.contains("ollama.chat_model = \"llama3.2\"  (default)"));
    assert!(stdout.contains("paths.data_dir = "));
    assert!(stdout.contains("(env S247_DATA_DIR)"));

    let (mut json_cmd, dirs_json) = common::s247();
    json_cmd
        .env_remove("S247_OLLAMA_URL")
        .args(["config", "show", "--json"]);
    let json_out = json_cmd.output().expect("run json");
    assert_eq!(json_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).expect("json");
    assert_eq!(parsed["config_file"]["state"], "not_found");
    assert_eq!(
        parsed["paths"]["config_dir"],
        dirs_json.config_path().to_string_lossy().as_ref()
    );
    assert_eq!(
        parsed["paths"]["data_dir"],
        dirs_json.data_path().to_string_lossy().as_ref()
    );
    assert_eq!(
        parsed["values"]["ollama.base_url"]["value"],
        "http://127.0.0.1:11434"
    );
    assert_eq!(parsed["values"]["ollama.base_url"]["source"], "default");
    assert_eq!(parsed["values"]["retrieval.top_k"]["value"], 5);
    assert_eq!(parsed["values"]["chunking.respect_headings"]["value"], true);
    assert!(parsed["values"]["crawl.seed_urls"]["value"].is_array());
    assert!(dirs.config_path().exists());
}

#[test]
fn config_show_reports_every_layer_source_correctly() {
    let (mut cmd, dirs) = common::s247();
    fs::write(
        dirs.config_path().join("config.toml"),
        r#"
[ollama]
base_url = "http://localhost:11434"
chat_model = "from-file"
embedding_model = "from-file-embed"

[retrieval]
top_k = 12
"#,
    )
    .expect("write config");

    let flag_data_dir = dirs.data_path().join("override");
    let out = cmd
        .env("S247_CHAT_MODEL", "qwen3.5:4b")
        .args([
            "--ollama-url",
            "http://[::1]:11434",
            "--data-dir",
            flag_data_dir.to_str().expect("utf8"),
            "config",
            "show",
            "--json",
        ])
        .output()
        .expect("run");

    assert_eq!(out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed["config_file"]["state"], "loaded");
    assert_eq!(
        parsed["values"]["ollama.base_url"]["value"],
        "http://[::1]:11434"
    );
    assert_eq!(
        parsed["values"]["ollama.base_url"]["source"],
        "flag --ollama-url"
    );
    assert_eq!(parsed["values"]["ollama.chat_model"]["value"], "qwen3.5:4b");
    assert_eq!(
        parsed["values"]["ollama.chat_model"]["source"],
        "env S247_CHAT_MODEL"
    );
    assert_eq!(
        parsed["values"]["ollama.embedding_model"]["value"],
        "from-file-embed"
    );
    assert_eq!(parsed["values"]["ollama.embedding_model"]["source"], "file");
    assert_eq!(parsed["values"]["retrieval.top_k"]["value"], 12);
    assert_eq!(parsed["values"]["retrieval.top_k"]["source"], "file");
    assert_eq!(
        parsed["values"]["paths.data_dir"]["source"],
        "flag --data-dir"
    );
    assert_eq!(parsed["values"]["chunking.max_chars"]["source"], "default");
}

#[test]
fn explicit_config_file_loaded_or_missing_errors() {
    let (mut ok_cmd, dirs) = common::s247();
    let custom_file = dirs.config_path().join("custom.toml");
    fs::write(&custom_file, "[retrieval]\ntop_k = 9\n").expect("write custom");

    let ok_out = ok_cmd
        .args([
            "--config",
            custom_file.to_str().expect("utf8"),
            "config",
            "show",
            "--json",
        ])
        .output()
        .expect("run");
    assert_eq!(ok_out.status.code(), Some(0));
    let parsed: serde_json::Value = serde_json::from_slice(&ok_out.stdout).expect("json");
    assert_eq!(parsed["config_file"]["state"], "loaded_explicit");
    assert_eq!(parsed["values"]["retrieval.top_k"]["value"], 9);

    let (mut bad_cmd, dirs2) = common::s247();
    let missing = dirs2.config_path().join("does-not-exist.toml");
    let bad_out = bad_cmd
        .args([
            "--config",
            missing.to_str().expect("utf8"),
            "config",
            "show",
        ])
        .output()
        .expect("run");
    assert_eq!(bad_out.status.code(), Some(1));
    let stderr = String::from_utf8(bad_out.stderr).expect("utf8");
    assert!(stderr.contains("does-not-exist.toml"));
    assert!(stderr.contains("--config"));
}

#[test]
fn invalid_config_and_non_loopback_urls_exit_1() {
    // Unknown field in TOML
    let (mut cmd1, dirs1) = common::s247();
    fs::write(
        dirs1.config_path().join("config.toml"),
        "[ollama]\nunknown = 42\n",
    )
    .expect("write");
    let out1 = cmd1.args(["config", "show"]).output().expect("run");
    assert_eq!(out1.status.code(), Some(1));
    let err1 = String::from_utf8(out1.stderr).expect("utf8");
    assert!(err1.contains("config.toml"));
    assert!(err1.contains("unknown"));

    // Malformed TOML
    let (mut cmd2, dirs2) = common::s247();
    fs::write(dirs2.config_path().join("config.toml"), "[ollama\nbad =").expect("write");
    let out2 = cmd2.args(["config", "show"]).output().expect("run");
    assert_eq!(out2.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out2.stderr).contains("config.toml"));

    // Non-loopback CLI flag
    let (mut cmd3, _dirs3) = common::s247();
    let out3 = cmd3
        .args(["--ollama-url", "http://192.168.1.3:11434", "status"])
        .output()
        .expect("run");
    assert_eq!(out3.status.code(), Some(1));
    let err3 = String::from_utf8(out3.stderr).expect("utf8");
    assert!(err3.contains("ollama.base_url"));
    assert!(err3.contains("--ollama-url"));

    // Non-loopback env var in JSON mode prints JSON error to stdout
    let (mut cmd4, _dirs4) = common::s247();
    let out4 = cmd4
        .env("S247_OLLAMA_URL", "http://example.com")
        .args(["--json", "config", "show"])
        .output()
        .expect("run");
    assert_eq!(out4.status.code(), Some(1));
    assert!(out4.stderr.is_empty());
    let parsed: serde_json::Value = serde_json::from_slice(&out4.stdout).expect("json error");
    assert_eq!(parsed["error"]["kind"], "config");
    let msg = parsed["error"]["message"].as_str().expect("msg");
    assert!(msg.contains("ollama.base_url"));
    assert!(msg.contains("S247_OLLAMA_URL"));
}
