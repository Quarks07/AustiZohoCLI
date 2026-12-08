//! Smoke and CLI surface tests that run the compiled `s247` binary.

mod common;

use std::io::{Read, Write};
use std::process::{Output, Stdio};

fn run_s247(args: &[&str]) -> Output {
    let (mut cmd, _dirs) = common::s247();
    cmd.args(args)
        .output()
        .expect("failed to run the s247 binary")
}

#[test]
fn version_prints_name_and_package_version() {
    let out = run_s247(&["--version"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert_eq!(stdout.trim(), format!("s247 {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn help_describes_the_tool() {
    let out = run_s247(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("Site24x7"));
    assert!(stdout.contains("Usage: s247"));

    for cmd_name in [
        "status", "config", "update", "docs", "index", "search", "ask", "explain", "chat", "mcp",
    ] {
        assert!(
            stdout.contains(cmd_name),
            "--help missing subcommand {cmd_name}:\n{stdout}"
        );
    }
    for flag in [
        "--json",
        "-v",
        "--verbose",
        "-q",
        "--quiet",
        "--config",
        "--data-dir",
        "--ollama-url",
        "--local-only",
        "--backend",
    ] {
        assert!(
            stdout.contains(flag),
            "--help missing global option {flag}:\n{stdout}"
        );
    }
}

#[test]
fn subcommand_helps_list_nested_commands() {
    let docs_help = run_s247(&["docs", "--help"]);
    assert!(docs_help.status.success());
    let stdout = String::from_utf8(docs_help.stdout).expect("utf8");
    assert!(stdout.contains("list"));
    assert!(stdout.contains("show"));

    let cfg_help = run_s247(&["config", "--help"]);
    assert!(cfg_help.status.success());
    let cfg_stdout = String::from_utf8(cfg_help.stdout).expect("utf8");
    assert!(cfg_stdout.contains("show"));
}

#[test]
fn no_arguments_launches_interactive_session() {
    let (mut cmd, _dirs) = common::s247();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn bare s247");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"/help\n/exit\n")
        .expect("write stdin");
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("/status"));
    assert!(stdout.contains("/exit"));
}

#[test]
fn usage_errors_exit_with_code_2() {
    let bad_invocations: &[&[&str]] = &[
        &["unknown-subcommand"],
        &["status", "--bogus-flag"],
        &["search", "--top-k", "0", "alerts"],
        &["search", "--top-k", "51", "alerts"],
        &["search", "alerts", "--threshold", "1.5"],
        &["search", "alerts", "--threshold", "NaN"],
        &["search", "   "],
        &["ask", ""],
        &["explain", " \t "],
        &["docs", "show", "0"],
        &["docs", "list", "--limit", "0"],
        &["docs", "list", "--limit", "10001"],
        &["docs", "list", "--status", "bogus"],
        &["update", "--max-pages", "0"],
        &["index", "--batch-size", "0"],
        &["index", "--batch-size", "257"],
        &["-v", "-q", "status"],
    ];

    for args in bad_invocations {
        let out = run_s247(args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "expected exit 2 for {args:?}, stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn global_json_flag_works_after_subcommand() {
    let out = run_s247(&["docs", "list", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(parsed["database"], "not_created");
}

#[test]
fn broken_pipe_exits_zero_quietly() {
    let (mut cmd, _dirs) = common::s247();
    let mut child = cmd
        .args(["config", "show"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");

    // Close the read end immediately so the child hits BrokenPipe while writing stdout.
    let stdout = child.stdout.take().expect("stdout pipe");
    drop(stdout);

    let status = child.wait().expect("wait");
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut stderr).expect("read stderr");
    }
    assert_eq!(status.code(), Some(0));
    assert!(
        stderr.is_empty(),
        "unexpected stderr on broken pipe: {stderr}"
    );
}
