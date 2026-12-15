use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use serde_json::Value;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_s247")
}

#[test]
fn cli_version_and_help_exit_zero() {
    for flag in ["--version", "--help"] {
        let out = Command::new(bin_path())
            .arg(flag)
            .output()
            .expect("spawn s247");
        assert!(
            out.status.success(),
            "s247 {flag} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(!stdout.trim().is_empty());
    }
}

#[test]
fn cli_monitors_list_json_sort_desc_and_csv_columns() {
    let json_out = Command::new(bin_path())
        .args([
            "monitors",
            "list",
            "--mock",
            "--sort",
            "response_time",
            "--desc",
            "--format",
            "json",
        ])
        .output()
        .expect("run monitors list json");
    assert!(
        json_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&json_out.stderr)
    );

    let parsed: Value = serde_json::from_slice(&json_out.stdout).expect("valid JSON");
    let items = parsed["items"].as_array().expect("items array");
    assert_eq!(items.len(), 12);

    let mut prev_rt: Option<f64> = None;
    let mut saw_none = false;
    for item in items {
        match item["response_time_ms"].as_f64() {
            Some(rt) => {
                assert!(!saw_none, "non-null response_time appeared after null");
                if let Some(prev) = prev_rt {
                    assert!(
                        prev >= rt,
                        "expected descending response_time_ms, got {prev} before {rt}"
                    );
                }
                prev_rt = Some(rt);
            }
            None => {
                saw_none = true;
            }
        }
    }

    let csv_out = Command::new(bin_path())
        .args([
            "monitors",
            "list",
            "--mock",
            "--status",
            "down,trouble",
            "--columns",
            "name,status,rt",
            "--format",
            "csv",
        ])
        .output()
        .expect("run monitors list csv");
    assert!(
        csv_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&csv_out.stderr)
    );
    let csv_text = String::from_utf8_lossy(&csv_out.stdout);
    let lines: Vec<&str> = csv_text.lines().collect();
    assert_eq!(lines.len(), 4, "expected header + 3 down/trouble rows");
    assert_eq!(lines[0], "name,status,response_time_ms");
}

#[test]
fn cli_events_pagination_dashboard_and_reports() {
    let p1_out = Command::new(bin_path())
        .args([
            "events", "--mock", "list", "--page", "1", "--limit", "25", "--format", "json",
        ])
        .output()
        .expect("run events page 1");
    assert!(p1_out.status.success());
    let p1: Value = serde_json::from_slice(&p1_out.stdout).expect("page 1 json");
    let total_items = p1["total_items"].as_u64().expect("total_items") as usize;
    assert!(total_items >= 30);
    assert_eq!(p1["items"].as_array().map(Vec::len), Some(25));

    let p2_out = Command::new(bin_path())
        .args([
            "events", "list", "--mock", "--page", "2", "--limit", "25", "--format", "json",
        ])
        .output()
        .expect("run events page 2");
    assert!(p2_out.status.success());
    let p2: Value = serde_json::from_slice(&p2_out.stdout).expect("page 2 json");
    assert_eq!(
        p2["total_items"].as_u64().expect("page 2 total_items") as usize,
        total_items
    );
    assert_eq!(p2["items"].as_array().map(Vec::len), Some(total_items - 25));

    let dash_out = Command::new(bin_path())
        .args(["dashboard", "overview", "--mock", "--format", "json"])
        .output()
        .expect("run dashboard overview");
    assert!(dash_out.status.success());
    let dash: Value = serde_json::from_slice(&dash_out.stdout).expect("dashboard json");
    assert_eq!(dash["total_monitors"].as_u64(), Some(12));

    let avail_out = Command::new(bin_path())
        .args([
            "reports",
            "availability",
            "--mock",
            "--group",
            "grp_prod_web",
            "--period",
            "7d",
            "--format",
            "json",
        ])
        .output()
        .expect("run reports availability");
    assert!(avail_out.status.success());
    let avail: Value = serde_json::from_slice(&avail_out.stdout).expect("availability json");
    assert_eq!(avail.as_array().map(Vec::len), Some(3));

    // Phase 1 RCA CLI commands (outages, alerting, maintenance)
    let rca_outages = Command::new(bin_path())
        .args([
            "rca",
            "outages",
            "--mock",
            "--monitor",
            "mon-103",
            "--dependents",
            "mon-104",
            "--days",
            "30",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca outages");
    assert!(rca_outages.status.success());
    let rca_out_json: Value =
        serde_json::from_slice(&rca_outages.stdout).expect("rca outages json");
    assert_eq!(rca_out_json["total_outages"], 5);

    let rca_alert = Command::new(bin_path())
        .args(["rca", "alerting", "--mock", "--format", "json"])
        .output()
        .expect("run rca alerting");
    assert!(rca_alert.status.success());
    let rca_alert_json: Value =
        serde_json::from_slice(&rca_alert.stdout).expect("rca alerting json");
    assert_eq!(rca_alert_json["monitors_audited"], 12);

    let rca_maint = Command::new(bin_path())
        .args(["rca", "maintenance", "--mock", "--format", "csv"])
        .output()
        .expect("run rca maintenance csv");
    assert!(rca_maint.status.success());
    let rca_maint_csv = String::from_utf8_lossy(&rca_maint.stdout);
    assert!(
        rca_maint_csv
            .starts_with("action,target_monitor_id,maintenance_id,rationale,suggested_window")
    );

    let rca_deps = Command::new(bin_path())
        .args([
            "rca",
            "deps",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca deps json");
    assert!(rca_deps.status.success());
    let deps_json: Value = serde_json::from_slice(&rca_deps.stdout).expect("deps json");
    assert_eq!(deps_json["addm_status"], "to_be_added_later");
    assert!(deps_json["blast_radius_count"].as_u64().unwrap_or(0) >= 1);

    let rca_activity = Command::new(bin_path())
        .args([
            "rca",
            "activity",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca activity json");
    assert!(rca_activity.status.success());
    let act_json: Value = serde_json::from_slice(&rca_activity.stdout).expect("activity json");
    assert_eq!(act_json["azure_logs_checked"], false);
    assert_eq!(act_json["attribution"], "BOTH_INTERNAL_AND_EXTERNAL");

    let rca_auto_audit = Command::new(bin_path())
        .args([
            "rca",
            "automation",
            "audit",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca automation audit json");
    assert!(rca_auto_audit.status.success());
    let auto_json: Value = serde_json::from_slice(&rca_auto_audit.stdout).expect("auto audit json");
    assert!(
        !auto_json["unmapped_automations"]
            .as_array()
            .expect("unmapped")
            .is_empty()
    );

    let rca_auto_apply = Command::new(bin_path())
        .args([
            "rca",
            "automation",
            "apply",
            "--mock",
            "--mode",
            "reuse",
            "--monitors",
            "mon-103",
            "--automation-id",
            "act-201",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca automation apply dry-run");
    assert!(rca_auto_apply.status.success());
    let apply_json: Value =
        serde_json::from_slice(&rca_auto_apply.stdout).expect("auto apply json");
    assert_eq!(apply_json["executed"], false);

    let rca_auto_delete = Command::new(bin_path())
        .args([
            "rca",
            "automation",
            "delete",
            "--mock",
            "--id",
            "act-201",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca automation delete dry-run");
    assert!(rca_auto_delete.status.success());
    let delete_json: Value =
        serde_json::from_slice(&rca_auto_delete.stdout).expect("auto delete json");
    assert_eq!(delete_json["executed"], false);

    let rca_full = Command::new(bin_path())
        .args([
            "rca",
            "full",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ])
        .output()
        .expect("run rca full json");
    assert!(rca_full.status.success());
    let full_json: Value = serde_json::from_slice(&rca_full.stdout).expect("full rca json");
    assert_eq!(full_json["monitor"]["monitor_id"], "mon-103");
    assert!(full_json["automation_audit"].is_object());
}

#[test]
fn cli_error_handling_and_broken_pipe() {
    let bad_col = Command::new(bin_path())
        .args(["monitors", "list", "--mock", "--columns", "nonexistent_col"])
        .output()
        .expect("run bad column");
    assert!(!bad_col.status.success());
    let bad_col_err = String::from_utf8_lossy(&bad_col.stderr);
    assert!(
        bad_col_err.contains("Valid columns:"),
        "expected valid columns hint in stderr, got: {bad_col_err}"
    );
    assert!(!bad_col_err.contains("panicked"));

    let missing_target = Command::new(bin_path())
        .args(["reports", "availability", "--mock"])
        .output()
        .expect("run missing target");
    assert!(!missing_target.status.success());

    // Simulate piping to `head -n 2` by closing stdout early and checking clean exit 0
    let mut child = Command::new(bin_path())
        .args(["events", "list", "--mock"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn events list for broken pipe test");

    {
        let stdout = child.stdout.take().expect("piped stdout");
        let mut reader = BufReader::new(stdout);
        let mut first_line = String::new();
        let bytes = reader.read_line(&mut first_line).expect("read first line");
        assert!(bytes > 0);
        // Drop `reader` immediately to close the pipe read end
    }

    let output = child.wait_with_output().expect("wait for child");
    assert!(
        output.status.success(),
        "expected exit 0 on broken pipe, got {:?}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains("panicked"));
}
