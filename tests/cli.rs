//! Smoke tests that run the compiled `s247` binary.

use std::process::{Command, Output};

fn s247(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_s247"))
        .args(args)
        .output()
        .expect("failed to run the s247 binary")
}

#[test]
fn version_prints_name_and_package_version() {
    let out = s247(&["--version"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert_eq!(stdout.trim(), format!("s247 {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn help_describes_the_tool() {
    let out = s247(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("stdout is UTF-8");
    assert!(stdout.contains("Site24x7"));
    assert!(stdout.contains("Usage: s247"));
}

#[test]
fn no_arguments_prints_help_and_exits_with_usage_code() {
    let out = s247(&[]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8(out.stderr).expect("stderr is UTF-8");
    assert!(stderr.contains("Usage: s247"));
}
