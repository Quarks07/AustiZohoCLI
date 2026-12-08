//! Smoke and CLI surface tests that run the compiled `s247` binary.

mod common;

use std::io::Read;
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
        "status", "config", "update", "docs", "index", "search", "ask", "explain", "chat",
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
fn no_arguments_prints_help_and_exits_with_usage_code() {
    let out = run_s247(&[]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8(out.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("Usage: s247"));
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
fn unimplemented_commands_parse_args_and_exit_3_human_and_json() {
    let cases: &[(&[&str], &str, &str)] = &[
        (
            &[
                "update",
                "--seed",
                "https://www.site24x7.com/help/",
                "--dry-run",
                "--max-pages",
                "10",
                "--max-depth",
                "2",
                "--force",
            ],
            "update",
            "M2",
        ),
        (
            &["docs", "list", "--limit", "25", "--status", "ACTIVE"],
            "docs list",
            "M2",
        ),
        (&["docs", "show", "42"], "docs show", "M2"),
        (
            &["index", "--batch-size", "32", "--force", "--dry-run"],
            "index",
            "M3",
        ),
        (
            &["search", "alerts", "--top-k", "5", "--threshold", "-0.25"],
            "search",
            "M3",
        ),
        (
            &["ask", "How do monitors work?", "--top-k", "4"],
            "ask",
            "M4",
        ),
        (&["explain", "server monitoring"], "explain", "M5"),
        (&["chat"], "chat", "M5"),
    ];

    for (args, expected_cmd, expected_milestone) in cases {
        let human = run_s247(args);
        assert_eq!(human.status.code(), Some(3), "human {args:?}");
        assert!(
            human.stdout.is_empty(),
            "human stdout not empty for {args:?}"
        );
        let stderr = String::from_utf8(human.stderr).expect("utf8");
        let expected_line = format!(
            "error: `s247 {expected_cmd}` is not implemented yet (planned for {expected_milestone})"
        );
        assert_eq!(stderr.trim_end_matches('\n'), expected_line);
        assert_eq!(
            stderr.lines().count(),
            1,
            "expected 1 line on stderr for {args:?}"
        );

        let mut json_args = vec!["--json"];
        json_args.extend_from_slice(args);
        let json_out = run_s247(&json_args);
        assert_eq!(json_out.status.code(), Some(3), "json {args:?}");
        assert!(
            json_out.stderr.is_empty(),
            "json stderr not empty for {args:?}"
        );
        let parsed: serde_json::Value =
            serde_json::from_slice(&json_out.stdout).expect("valid JSON error");
        assert_eq!(parsed["error"]["kind"], "not_implemented");
        assert_eq!(parsed["error"]["command"], *expected_cmd);
        assert_eq!(parsed["error"]["milestone"], *expected_milestone);
        assert_eq!(
            parsed["error"]["message"],
            format!(
                "`s247 {expected_cmd}` is not implemented yet (planned for {expected_milestone})"
            )
        );
    }
}

#[test]
fn global_json_flag_works_after_subcommand() {
    let out = run_s247(&["search", "alerts", "--json"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stderr.is_empty());
    let parsed: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid JSON");
    assert_eq!(parsed["error"]["kind"], "not_implemented");
    assert_eq!(parsed["error"]["command"], "search");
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
