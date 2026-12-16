use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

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

#[test]
fn mcp_stdio_json_rpc_end_to_end() {
    let mut child = Command::new(bin_path())
        .args(["mcp", "--mock"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn s247 mcp --mock");

    let messages = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "e2e-test", "version": "0.1.0" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "get_dashboard_overview",
                "arguments": { "group_by": "overview" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "list_monitors",
                "arguments": {
                    "statuses": ["down", "trouble"],
                    "sort_by": "response_time",
                    "desc": true
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "get_availability_report",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "list_monitors",
                "arguments": {
                    "statuses": "down,trouble",
                    "limit": null
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "prompts/list",
            "params": {}
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "prompts/get",
            "params": {
                "name": "triage"
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "prompts/get",
            "params": {
                "name": "timeline",
                "arguments": { "id_or_name": "mon-103" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "prompts/get",
            "params": {
                "name": "sla",
                "arguments": { "group_id": "grp_core_api", "period": "30d" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "get_triage_snapshot",
                "arguments": { "limit": 5, "events_limit": 5 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "get_monitor_timeline",
                "arguments": { "monitor_id": "mon-103", "period": "7d", "logs_limit": 3 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "list_monitor_groups",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "analyze_outage_patterns",
                "arguments": { "monitor_id": "mon-103", "dependent_monitor_ids": ["mon-104"], "days": 30 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "tools/call",
            "params": {
                "name": "audit_alerting_config",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 16,
            "method": "tools/call",
            "params": {
                "name": "audit_maintenance",
                "arguments": {}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "tools/call",
            "params": {
                "name": "get_dependency_impact",
                "arguments": { "monitor_id": "mon-103" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "tools/call",
            "params": {
                "name": "analyze_activity_changes",
                "arguments": { "monitor_id": "mon-103", "hours": 24 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "tools/call",
            "params": {
                "name": "audit_it_automations",
                "arguments": { "monitor_id": "mon-103" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "apply_it_automation",
                "arguments": {
                    "mode": "reuse",
                    "destination_monitor_ids": "mon-103",
                    "automation_id": "act-201"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "tools/call",
            "params": {
                "name": "run_full_rca",
                "arguments": { "monitor_id": "mon-103", "days": 30, "activity_hours": 24 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "tools/call",
            "params": {
                "name": "preview_it_automation",
                "arguments": {
                    "mode": "reuse",
                    "destination_monitor_ids": ["mon-103"],
                    "automation_id": "act-201"
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 23,
            "method": "tools/call",
            "params": {
                "name": "inspect_problems",
                "arguments": { "period": "30d", "problem_id": "prob-9001" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 24,
            "method": "tools/call",
            "params": {
                "name": "get_anomaly_insights",
                "arguments": { "period": "7d" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 25,
            "method": "tools/call",
            "params": {
                "name": "get_security_posture",
                "arguments": { "days_to_expiry": 30 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 26,
            "method": "tools/call",
            "params": {
                "name": "get_performance_rankings",
                "arguments": { "monitor_type": "URL", "limit": 5 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 27,
            "method": "tools/call",
            "params": {
                "name": "get_sla_executive_report",
                "arguments": { "group_id": "grp_prod_web" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 28,
            "method": "tools/call",
            "params": {
                "name": "get_org_context",
                "arguments": { "monitor_id": "mon-103" }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 29,
            "method": "tools/call",
            "params": {
                "name": "discover_site24x7_apis",
                "arguments": { "domain": "network", "limit": 5 }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": {
                "name": "execute_site24x7_api",
                "arguments": {
                    "operation_id": "org.tags.create",
                    "body": { "tag_name": "dryrun" }
                }
            }
        }),
    ];

    {
        let mut stdin = child.stdin.take().expect("piped stdin");
        for msg in &messages {
            writeln!(stdin, "{msg}").expect("write json-rpc line");
        }
        stdin.flush().expect("flush stdin");
    } // Closing stdin signals EOF to the MCP server

    let output = child.wait_with_output().expect("wait for mcp server");
    assert!(
        output.status.success(),
        "MCP server exited non-zero: {:?}, stderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout_str = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout_str
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        30,
        "expected 30 JSON-RPC responses, got:\n{stdout_str}"
    );

    let mut by_id: HashMap<i64, Value> = HashMap::new();
    for line in lines {
        let parsed: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("non-JSON line on stdout ({e}): {line}"));
        assert_eq!(parsed["jsonrpc"], "2.0");
        let id = parsed["id"].as_i64().expect("response id");
        by_id.insert(id, parsed);
    }

    // 1. initialize
    assert_eq!(by_id[&1]["result"]["serverInfo"]["name"], "s247");

    // 2. tools/list -> all 21 expected tools
    let tools = by_id[&2]["result"]["tools"]
        .as_array()
        .expect("tools array");
    let tool_names: HashSet<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    let expected_tools = [
        "list_monitors",
        "get_monitor",
        "list_monitor_groups",
        "get_dashboard_overview",
        "list_events",
        "get_availability_report",
        "get_performance_report",
        "get_summary_report",
        "get_outages_report",
        "get_poll_logs",
        "get_triage_snapshot",
        "get_monitor_timeline",
        "analyze_outage_patterns",
        "audit_alerting_config",
        "audit_maintenance",
        "get_dependency_impact",
        "analyze_activity_changes",
        "audit_it_automations",
        "preview_it_automation",
        "apply_it_automation",
        "run_full_rca",
        "inspect_problems",
        "get_anomaly_insights",
        "get_security_posture",
        "get_performance_rankings",
        "get_sla_executive_report",
        "get_org_context",
        "discover_site24x7_apis",
        "execute_site24x7_api",
    ];
    assert_eq!(tool_names.len(), 29);
    for expected in expected_tools {
        assert!(tool_names.contains(expected), "missing tool {expected}");
    }

    // 3. get_dashboard_overview (compact JSON, percentiles + outliers)
    let dash_res = &by_id[&3]["result"];
    assert_ne!(dash_res["isError"], Value::Bool(true));
    let dash_text = dash_res["content"][0]["text"].as_str().expect("text");
    assert!(!dash_text.contains('\n'), "expected compact MCP JSON");
    let dash_payload: Value = serde_json::from_str(dash_text).expect("dashboard payload");
    assert_eq!(dash_payload["total_monitors"], 12);
    assert_eq!(dash_payload["down"], 2);
    assert!(dash_payload["p50_response_time_ms"].as_f64().is_some());

    // 4. list_monitors
    let mon_res = &by_id[&4]["result"];
    assert_ne!(mon_res["isError"], Value::Bool(true));
    let mon_payload: Value =
        serde_json::from_str(mon_res["content"][0]["text"].as_str().expect("text"))
            .expect("monitors payload");
    assert_eq!(mon_payload["total_items"], 3);
    assert_eq!(mon_payload["items"][0]["monitor_id"], "mon-103");

    // 5. get_availability_report with missing IDs -> tool-level error
    let err_res = &by_id[&5]["result"];
    assert_eq!(err_res["isError"], Value::Bool(true));
    let err_text = err_res["content"][0]["text"].as_str().unwrap_or("");
    assert!(err_text.contains("monitor_id"));

    // 6. list_monitors with comma-separated statuses string + null limit
    let lenient_res = &by_id[&6]["result"];
    assert_ne!(lenient_res["isError"], Value::Bool(true));
    let lenient_payload: Value =
        serde_json::from_str(lenient_res["content"][0]["text"].as_str().expect("text"))
            .expect("lenient payload");
    assert_eq!(lenient_payload["total_items"], 3);

    // 7. prompts/list -> all 19 expected prompts
    let prompts = by_id[&7]["result"]["prompts"]
        .as_array()
        .expect("prompts array");
    let prompt_names: HashSet<&str> = prompts.iter().filter_map(|p| p["name"].as_str()).collect();
    let expected_prompts = [
        "overview",
        "triage",
        "noc",
        "groups",
        "types",
        "monitors",
        "down",
        "slow",
        "monitor",
        "events",
        "alarms",
        "outages",
        "timeline",
        "availability",
        "sla",
        "sla-exec",
        "performance",
        "rankings",
        "summary",
        "logs",
        "problems",
        "anomalies",
        "security",
        "org",
        "outage-patterns",
        "alert-audit",
        "maint-audit",
        "deps",
        "activity",
        "automation",
        "rca",
        "api-explorer",
        "help",
    ];
    assert_eq!(prompt_names.len(), 33);
    for expected in expected_prompts {
        assert!(prompt_names.contains(expected), "missing prompt {expected}");
    }

    // 8-10. prompts/get for triage, timeline, sla
    let triage_msg = by_id[&8]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("triage prompt text");
    assert!(triage_msg.contains("get_triage_snapshot"));

    let timeline_msg = by_id[&9]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("timeline prompt text");
    assert!(timeline_msg.contains("mon-103"));
    assert!(timeline_msg.contains("get_monitor_timeline"));

    let sla_msg = by_id[&10]["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("sla prompt text");
    assert!(sla_msg.contains("grp_core_api"));
    assert!(sla_msg.contains("99.9"));

    // 11. get_triage_snapshot composite tool
    let triage_res = &by_id[&11]["result"];
    assert_ne!(triage_res["isError"], Value::Bool(true));
    let triage_text = triage_res["content"][0]["text"].as_str().expect("text");
    assert!(!triage_text.contains('\n'), "expected compact triage JSON");
    let triage_payload: Value = serde_json::from_str(triage_text).expect("triage payload");
    assert_eq!(triage_payload["overview"]["total_monitors"], 12);
    assert_eq!(
        triage_payload["latest_events"].as_array().map(Vec::len),
        Some(5)
    );

    // 12. get_monitor_timeline composite tool
    let tl_res = &by_id[&12]["result"];
    assert_ne!(tl_res["isError"], Value::Bool(true));
    let tl_text = tl_res["content"][0]["text"].as_str().expect("text");
    assert!(!tl_text.contains('\n'), "expected compact timeline JSON");
    let tl_payload: Value = serde_json::from_str(tl_text).expect("timeline payload");
    assert_eq!(tl_payload["monitor_id"], "mon-103");
    assert_eq!(tl_payload["poll_logs"].as_array().map(Vec::len), Some(3));

    // 13. list_monitor_groups with empty arguments
    let grp_res = &by_id[&13]["result"];
    assert_ne!(grp_res["isError"], Value::Bool(true));
    let grp_payload: Value =
        serde_json::from_str(grp_res["content"][0]["text"].as_str().expect("text"))
            .expect("groups payload");
    assert_eq!(grp_payload.as_array().map(Vec::len), Some(4));

    // 14-30. RCA + Phase 1 + 884-Op Catalog MCP tools
    for id in 14..=30 {
        let res = &by_id[&id]["result"];
        assert_ne!(res["isError"], Value::Bool(true), "tool id {id} errored");
        let text = res["content"][0]["text"].as_str().expect("text");
        assert!(!text.contains('\n'), "expected compact MCP JSON");
        let parsed: Value = serde_json::from_str(text).expect("valid JSON");
        if id == 29 {
            assert_eq!(parsed["total_catalog_operations"], 884);
        }
        if id == 30 {
            assert_eq!(parsed["executed"], false);
            assert_eq!(parsed["dry_run"], true);
        }
    }
}

#[test]
fn cli_ops_catalog_domain_shortcuts_and_lifecycle_mock() {
    let domains_out = Command::new(bin_path())
        .args(["ops", "domains", "--format", "json"])
        .output()
        .expect("ops domains");
    assert!(domains_out.status.success());
    let domains_val: Value = serde_json::from_slice(&domains_out.stdout).expect("domains json");
    assert_eq!(domains_val["total_items"], 20);

    let search_out = Command::new(bin_path())
        .args([
            "ops", "search", "devices", "--domain", "network", "--format", "json",
        ])
        .output()
        .expect("ops search");
    assert!(search_out.status.success());
    let search_val: Value = serde_json::from_slice(&search_out.stdout).expect("search json");
    assert!(search_val["total_items"].as_u64().unwrap_or(0) > 0);

    let desc_out = Command::new(bin_path())
        .args([
            "ops",
            "describe",
            "network.device_list.list",
            "--format",
            "json",
        ])
        .output()
        .expect("ops describe");
    assert!(desc_out.status.success());
    let desc_val: Value = serde_json::from_slice(&desc_out.stdout).expect("describe json");
    assert_eq!(desc_val["id"], "network.device_list.list");

    // Dry-run guardrail for write ops and monitor suspend
    let susp_dry = Command::new(bin_path())
        .args([
            "monitors", "suspend", "mon-103", "--mock", "--format", "json",
        ])
        .output()
        .expect("suspend dry");
    assert!(susp_dry.status.success());
    let susp_val: Value = serde_json::from_slice(&susp_dry.stdout).expect("susp json");
    assert_eq!(susp_val["executed"], false);
    assert_eq!(susp_val["dry_run"], true);

    let susp_ok = Command::new(bin_path())
        .args([
            "monitors",
            "suspend",
            "mon-103",
            "--confirm",
            "--mock",
            "--format",
            "json",
        ])
        .output()
        .expect("suspend confirm");
    assert!(susp_ok.status.success());
    let susp_ok_val: Value = serde_json::from_slice(&susp_ok.stdout).expect("susp ok json");
    assert_eq!(susp_ok_val["executed"], true);

    // Account Compatibility Alerts in --mock for internal and msp
    let msp_out = Command::new(bin_path())
        .args(["msp", "list", "--mock", "--format", "json"])
        .output()
        .expect("msp list mock");
    assert!(msp_out.status.success());
    let msp_val: Value = serde_json::from_slice(&msp_out.stdout).expect("msp json");
    assert_eq!(msp_val["alert"]["alert_code"], "PORTAL_TYPE_UNSUPPORTED");

    let net_out = Command::new(bin_path())
        .args(["network", "list", "--mock", "--format", "json"])
        .output()
        .expect("network list mock");
    assert!(net_out.status.success());
    let net_val: Value = serde_json::from_slice(&net_out.stdout).expect("net json");
    assert_eq!(net_val["executed"], true);
}

#[test]
fn cli_phase1_subcommands_and_segment_type_validation() {
    for args in [
        vec!["problems", "list", "--mock", "--format", "json"],
        vec!["anomalies", "list", "--mock", "--format", "json"],
        vec!["anomalies", "count", "--mock", "--format", "json"],
        vec!["anomalies", "settings", "--mock", "--format", "json"],
        vec!["security", "posture", "--mock", "--format", "json"],
        vec!["security", "ssl", "--mock", "--format", "json"],
        vec!["security", "defacement", "--mock", "--format", "json"],
        vec!["security", "rbl", "--mock", "--format", "json"],
        vec!["security", "brand", "--mock", "--format", "json"],
        vec!["org", "tags", "--mock", "--format", "json"],
        vec!["org", "rules", "--mock", "--format", "json"],
        vec!["org", "users", "--mock", "--format", "json"],
        vec!["org", "dashboards", "--mock", "--format", "json"],
        vec![
            "org",
            "context",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ],
        vec![
            "reports", "top-n", "--mock", "--type", "URL", "--format", "json",
        ],
        vec![
            "reports", "bottom-n", "--mock", "--type", "URL", "--format", "json",
        ],
        vec![
            "reports",
            "trend",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ],
        vec![
            "reports",
            "busy-hours",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ],
        vec![
            "reports",
            "sla",
            "--mock",
            "--group",
            "grp_prod_web",
            "--format",
            "json",
        ],
        vec!["reports", "fleet-counts", "--mock", "--format", "json"],
        vec![
            "rca",
            "native",
            "--mock",
            "--monitor",
            "mon-103",
            "--format",
            "json",
        ],
        vec!["rca", "automation", "logs", "--mock", "--format", "json"],
    ] {
        let out = Command::new(bin_path())
            .args(&args)
            .output()
            .expect("run cli");
        assert!(
            out.status.success(),
            "cmd {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        let _: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("invalid JSON for {:?}: {e}", args));
    }

    let bad_seg = Command::new(bin_path())
        .args([
            "reports",
            "busy-hours",
            "--mock",
            "--monitor",
            "mon-103",
            "--segment-type",
            "0",
        ])
        .output()
        .expect("run busy-hours segment 0");
    assert!(!bad_seg.status.success());
    assert!(String::from_utf8_lossy(&bad_seg.stderr).contains("segment_type"));

    let daemon_st = Command::new(bin_path())
        .args(["daemon", "status", "--format", "json"])
        .output()
        .expect("daemon status");
    assert!(daemon_st.status.success());
    let daemon_val: Value = serde_json::from_slice(&daemon_st.stdout).expect("daemon json");
    assert!(daemon_val["running"].is_boolean());
}
