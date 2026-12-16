pub mod params;
pub mod prompts;
pub mod server;

use std::sync::Arc;

use rmcp::ServiceExt;
use rmcp::transport::stdio;

use crate::api::Site24x7Service;
use crate::error::AppError;

pub use server::Site24x7McpServer;

/// Launches the Site24x7 MCP server on `stdin`/`stdout` until client disconnect (EOF).
///
/// All diagnostics and lifecycle logs go strictly to `stderr` via `tracing`.
pub async fn run_stdio_server(
    service: Site24x7Service,
    modules: &[String],
) -> Result<(), AppError> {
    tracing::info!(
        mock = service.client().is_mock(),
        modules = ?modules,
        "Starting s247 MCP stdio server"
    );

    let server = Site24x7McpServer::with_modules(Arc::new(service), modules);
    let running = server.serve(stdio()).await.map_err(|err| {
        AppError::Other(anyhow::anyhow!(
            "MCP stdio server initialization failed: {err}"
        ))
    })?;

    running.waiting().await.map_err(|err| {
        AppError::Other(anyhow::anyhow!(
            "MCP stdio server terminated with error: {err}"
        ))
    })?;

    tracing::info!("s247 MCP stdio server shut down cleanly");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    use rmcp::ServerHandler;
    use rmcp::handler::server::wrapper::Parameters;
    use rmcp::model::ContentBlock;

    use crate::api::{MonitorRecord, PaginatedResult, Site24x7Client};
    use crate::auth::AuthManager;
    use crate::auth::store::{TokenBundle, TokenStore};
    use crate::config::AppConfig;

    use super::params::{
        AnalyzeActivityChangesParams, AnalyzeOutagePatternsParams, ApplyItAutomationParams,
        AuditAlertingConfigParams, AuditItAutomationsParams, AuditMaintenanceParams,
        AvailabilityReportParams, DashboardOverviewParams, DiscoverSite24x7ApisParams,
        ExecuteSite24x7ApiParams, GetAnomalyInsightsParams, GetDependencyImpactParams,
        GetMonitorParams, GetOrgContextParams, GetPerformanceRankingsParams,
        GetSecurityPostureParams, GetSlaExecutiveReportParams, InspectProblemsParams,
        ListEventsParams, ListMonitorsParams, MonitorTimelineParams, OutagesReportParams,
        PerformanceReportParams, PollLogsParams, PreviewItAutomationParams, RunFullRcaParams,
        SummaryReportParams, TriageSnapshotParams,
    };

    struct EmptyTokenStore;

    impl TokenStore for EmptyTokenStore {
        fn load(&self) -> Result<Option<TokenBundle>, AppError> {
            Ok(None)
        }

        fn save(&self, _bundle: &TokenBundle) -> Result<(), AppError> {
            Ok(())
        }

        fn delete(&self) -> Result<(), AppError> {
            Ok(())
        }

        fn backend_description(&self) -> String {
            "empty-test".to_string()
        }
    }

    fn mock_mcp_server() -> Site24x7McpServer {
        Site24x7McpServer::new(Arc::new(Site24x7Service::new(Site24x7Client::mock())))
    }

    fn extract_text(result: &rmcp::model::CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| match c {
                ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn all_twenty_nine_tools_register_with_valid_schemas_and_server_info() {
        let server = mock_mcp_server();
        let tools = server.registered_tools();
        assert_eq!(tools.len(), 29);

        let names: HashSet<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        let expected = [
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
        for name in expected {
            assert!(names.contains(name), "missing tool {name}");
        }

        let preview_tool = tools
            .iter()
            .find(|t| t.name == "preview_it_automation")
            .expect("preview_it_automation");
        let preview_ann = preview_tool
            .annotations
            .as_ref()
            .expect("preview annotations");
        assert_eq!(preview_ann.read_only_hint, Some(true));
        assert_eq!(preview_ann.destructive_hint, Some(false));
        assert_eq!(preview_ann.idempotent_hint, Some(true));

        let apply_tool = tools
            .iter()
            .find(|t| t.name == "apply_it_automation")
            .expect("apply_it_automation");
        let apply_ann = apply_tool.annotations.as_ref().expect("apply annotations");
        assert_eq!(apply_ann.read_only_hint, Some(false));
        assert_eq!(apply_ann.destructive_hint, Some(true));

        let exec_tool = tools
            .iter()
            .find(|t| t.name == "execute_site24x7_api")
            .expect("execute_site24x7_api");
        let exec_ann = exec_tool.annotations.as_ref().expect("exec annotations");
        assert_eq!(exec_ann.read_only_hint, Some(false));
        assert_eq!(exec_ann.destructive_hint, Some(true));

        for tool in &tools {
            if tool.name != "apply_it_automation" && tool.name != "execute_site24x7_api" {
                let ann = tool
                    .annotations
                    .as_ref()
                    .unwrap_or_else(|| panic!("missing annotations on {}", tool.name));
                assert_eq!(
                    ann.read_only_hint,
                    Some(true),
                    "tool {} must set readOnlyHint=true",
                    tool.name
                );
                assert_eq!(
                    ann.destructive_hint,
                    Some(false),
                    "tool {} must set destructiveHint=false",
                    tool.name
                );
            }
        }

        for tool in &tools {
            let schema_val = tool.schema_as_json_value();
            assert!(
                schema_val.is_object(),
                "tool {} schema must be JSON object",
                tool.name
            );
            assert!(
                tool.description.as_ref().is_some_and(|d| !d.is_empty()),
                "tool {} must have a description",
                tool.name
            );
        }

        let info = server.get_info();
        assert!(info.capabilities.tools.is_some());
        assert!(info.capabilities.prompts.is_some());
        assert_eq!(info.server_info.name, "s247");
        assert!(info.instructions.is_some());

        let prompts = server.registered_prompts();
        assert_eq!(prompts.len(), 33);
        let prompt_names: HashSet<&str> = prompts.iter().map(|p| p.name.as_str()).collect();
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
        for pname in expected_prompts {
            assert!(prompt_names.contains(pname), "missing prompt {pname}");
        }
    }

    #[test]
    fn mcp_modules_filter_dynamically_gates_tools() {
        let svc = Arc::new(Site24x7Service::new(Site24x7Client::mock()));
        let filtered = Site24x7McpServer::with_modules(
            svc,
            &[
                "core".to_string(),
                "security".to_string(),
                "ops".to_string(),
            ],
        );
        let names: HashSet<String> = filtered
            .registered_tools()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect();
        assert_eq!(names.len(), 10);
        assert!(names.contains("list_monitors"));
        assert!(names.contains("get_security_posture"));
        assert!(names.contains("discover_site24x7_apis"));
        assert!(names.contains("execute_site24x7_api"));
        assert!(!names.contains("run_full_rca"));
        assert!(!names.contains("get_org_context"));
    }

    #[tokio::test]
    async fn mcp_tools_execute_cleanly_against_mock_service() {
        let server = mock_mcp_server();

        // list_monitors with status filter & sort
        let list_res = server
            .list_monitors(Parameters(ListMonitorsParams {
                statuses: Some(vec!["down".into(), "trouble".into()]),
                sort_by: Some("response_time".into()),
                desc: Some(true),
                ..Default::default()
            }))
            .await
            .expect("list_monitors rpc ok");
        assert_ne!(list_res.is_error, Some(true));
        let parsed: PaginatedResult<MonitorRecord> =
            serde_json::from_str(&extract_text(&list_res)).expect("valid json");
        assert_eq!(parsed.total_items, 3);
        assert_eq!(parsed.items[0].monitor_id, "mon-103");

        // get_monitor valid + unknown (tool-level error)
        let ok_mon = server
            .get_monitor(Parameters(GetMonitorParams {
                id_or_name: "Payments Gateway API".into(),
            }))
            .await
            .expect("get_monitor rpc ok");
        assert_ne!(ok_mon.is_error, Some(true));
        assert!(extract_text(&ok_mon).contains("mon-103"));

        let missing_mon = server
            .get_monitor(Parameters(GetMonitorParams {
                id_or_name: "nonexistent-monitor".into(),
            }))
            .await
            .expect("unknown monitor returns CallToolResult::error, not Err");
        assert_eq!(missing_mon.is_error, Some(true));
        assert!(extract_text(&missing_mon).contains("not found"));

        // get_dashboard_overview across overview, group, and type
        for mode in ["overview", "group", "type"] {
            let dash = server
                .get_dashboard_overview(Parameters(DashboardOverviewParams {
                    group_by: Some(mode.into()),
                    ..Default::default()
                }))
                .await
                .expect("dashboard rpc ok");
            assert_ne!(dash.is_error, Some(true), "mode {mode} failed");
        }

        // list_events pagination
        let ev = server
            .list_events(Parameters(ListEventsParams {
                page: Some(1),
                limit: Some(25),
                ..Default::default()
            }))
            .await
            .expect("list_events rpc ok");
        assert_ne!(ev.is_error, Some(true));
        let ev_json: serde_json::Value =
            serde_json::from_str(&extract_text(&ev)).expect("events json");
        assert_eq!(ev_json["items"].as_array().map(Vec::len), Some(25));

        // get_availability_report valid group + missing both IDs -> tool-level error
        let avail_ok = server
            .get_availability_report(Parameters(AvailabilityReportParams {
                group_id: Some("grp_prod_web".into()),
                period: Some("7d".into()),
                ..Default::default()
            }))
            .await
            .expect("availability rpc ok");
        assert_ne!(avail_ok.is_error, Some(true));

        let avail_missing = server
            .get_availability_report(Parameters(AvailabilityReportParams::default()))
            .await
            .expect("missing args returns tool-level error");
        assert_eq!(avail_missing.is_error, Some(true));
        assert!(extract_text(&avail_missing).contains("monitor_id"));

        // Remaining tools smoke check
        let perf = server
            .get_performance_report(Parameters(PerformanceReportParams {
                monitor_id: Some("mon-103".into()),
                ..Default::default()
            }))
            .await
            .expect("perf rpc ok");
        assert_ne!(perf.is_error, Some(true));

        let summary = server
            .get_summary_report(Parameters(SummaryReportParams {
                monitor_id: "mon-101".into(),
                period: Some("24h".into()),
            }))
            .await
            .expect("summary rpc ok");
        assert_ne!(summary.is_error, Some(true));

        let outages = server
            .get_outages_report(Parameters(OutagesReportParams::default()))
            .await
            .expect("outages rpc ok");
        assert_ne!(outages.is_error, Some(true));

        let logs = server
            .get_poll_logs(Parameters(PollLogsParams {
                monitor_id: "mon-103".into(),
                date: None,
                limit: Some(2),
            }))
            .await
            .expect("logs rpc ok");
        assert_ne!(logs.is_error, Some(true));

        // Composite tools + compact JSON check (single-line, no pretty newlines)
        let triage = server
            .get_triage_snapshot(Parameters(TriageSnapshotParams {
                limit: Some(5),
                events_limit: Some(5),
                refresh: Some(false),
            }))
            .await
            .expect("triage rpc ok");
        assert_ne!(triage.is_error, Some(true));
        let triage_text = extract_text(&triage);
        assert!(!triage_text.contains('\n'), "expected compact MCP JSON");
        let triage_json: serde_json::Value =
            serde_json::from_str(&triage_text).expect("valid triage json");
        assert_eq!(triage_json["overview"]["total_monitors"], 12);
        assert!(
            triage_json["overview"]["p50_response_time_ms"]
                .as_f64()
                .is_some()
        );
        assert_eq!(
            triage_json["latest_events"].as_array().map(Vec::len),
            Some(5)
        );

        let timeline = server
            .get_monitor_timeline(Parameters(MonitorTimelineParams {
                monitor_id: "mon-103".into(),
                period: Some("7d".into()),
                logs_limit: Some(3),
                date: None,
                refresh: Some(false),
            }))
            .await
            .expect("timeline rpc ok");
        assert_ne!(timeline.is_error, Some(true));
        let timeline_json: serde_json::Value =
            serde_json::from_str(&extract_text(&timeline)).expect("valid timeline json");
        assert_eq!(timeline_json["monitor_id"], "mon-103");
        assert_eq!(timeline_json["poll_logs"].as_array().map(Vec::len), Some(3));

        // Phase 1 RCA MCP tools
        let patterns = server
            .analyze_outage_patterns(Parameters(AnalyzeOutagePatternsParams {
                monitor_id: "mon-103".into(),
                dependent_monitor_ids: Some(vec!["mon-104".into()]),
                days: Some(30),
                include_dependents: None,
                refresh: None,
            }))
            .await
            .expect("outage patterns rpc ok");
        assert_ne!(patterns.is_error, Some(true));
        let pat_json: serde_json::Value =
            serde_json::from_str(&extract_text(&patterns)).expect("patterns json");
        assert_eq!(pat_json["total_outages"], 5);

        let alert_audit = server
            .audit_alerting_config(Parameters(AuditAlertingConfigParams::default()))
            .await
            .expect("alert audit rpc ok");
        assert_ne!(alert_audit.is_error, Some(true));
        let alert_json: serde_json::Value =
            serde_json::from_str(&extract_text(&alert_audit)).expect("alert audit json");
        assert!(alert_json["critical_count"].as_u64().unwrap_or(0) >= 1);

        let maint_audit = server
            .audit_maintenance(Parameters(AuditMaintenanceParams::default()))
            .await
            .expect("maint audit rpc ok");
        assert_ne!(maint_audit.is_error, Some(true));
        let maint_json: serde_json::Value =
            serde_json::from_str(&extract_text(&maint_audit)).expect("maint audit json");
        assert!(
            !maint_json["recommendations"]
                .as_array()
                .expect("recs")
                .is_empty()
        );

        // Phase 2 RCA MCP tools
        let deps = server
            .get_dependency_impact(Parameters(GetDependencyImpactParams {
                monitor_id: "mon-103".into(),
                source: None,
                refresh: None,
            }))
            .await
            .expect("dependency impact rpc ok");
        assert_ne!(deps.is_error, Some(true));
        let deps_json: serde_json::Value =
            serde_json::from_str(&extract_text(&deps)).expect("deps json");
        assert_eq!(deps_json["addm_status"], "to_be_added_later");
        assert!(deps_json["blast_radius_count"].as_u64().unwrap_or(0) >= 1);

        let activity = server
            .analyze_activity_changes(Parameters(AnalyzeActivityChangesParams {
                monitor_id: "mon-103".into(),
                hours: Some(24),
                refresh: None,
            }))
            .await
            .expect("activity changes rpc ok");
        assert_ne!(activity.is_error, Some(true));
        let activity_json: serde_json::Value =
            serde_json::from_str(&extract_text(&activity)).expect("activity json");
        assert_eq!(activity_json["azure_logs_checked"], false);
        assert_eq!(activity_json["attribution"], "BOTH_INTERNAL_AND_EXTERNAL");

        // Phase 3 RCA MCP tools
        let auto_audit = server
            .audit_it_automations(Parameters(AuditItAutomationsParams {
                monitor_id: "mon-103".into(),
                refresh: None,
            }))
            .await
            .expect("audit it automations rpc ok");
        assert_ne!(auto_audit.is_error, Some(true));
        let auto_json: serde_json::Value =
            serde_json::from_str(&extract_text(&auto_audit)).expect("auto audit json");
        assert!(
            !auto_json["unmapped_automations"]
                .as_array()
                .expect("unmapped")
                .is_empty()
        );

        let ro_preview = server
            .preview_it_automation(Parameters(PreviewItAutomationParams {
                mode: "reuse".into(),
                destination_monitor_ids: vec!["mon-103".into()],
                automation_id: Some("act-201".into()),
                name: None,
                action_type: None,
                config: None,
            }))
            .await
            .expect("read-only preview rpc ok");
        assert_ne!(ro_preview.is_error, Some(true));
        let ro_json: serde_json::Value =
            serde_json::from_str(&extract_text(&ro_preview)).expect("ro preview json");
        assert_eq!(ro_json["executed"], false);

        let apply_preview = server
            .apply_it_automation(Parameters(ApplyItAutomationParams {
                mode: "reuse".into(),
                destination_monitor_ids: vec!["mon-103".into()],
                automation_id: Some("act-201".into()),
                name: None,
                action_type: None,
                config: None,
                dry_run: None,
                confirm: None,
            }))
            .await
            .expect("apply preview rpc ok");
        assert_ne!(apply_preview.is_error, Some(true));
        let apply_json: serde_json::Value =
            serde_json::from_str(&extract_text(&apply_preview)).expect("apply json");
        assert_eq!(apply_json["executed"], false);

        let full_rca = server
            .run_full_rca(Parameters(RunFullRcaParams {
                monitor_id: "mon-103".into(),
                days: Some(30),
                activity_hours: Some(24),
                refresh: None,
            }))
            .await
            .expect("full rca rpc ok");
        assert_ne!(full_rca.is_error, Some(true));
        let full_json: serde_json::Value =
            serde_json::from_str(&extract_text(&full_rca)).expect("full rca json");
        assert_eq!(full_json["monitor"]["monitor_id"], "mon-103");
        assert!(full_json["automation_audit"].is_object());

        let probs = server
            .inspect_problems(Parameters(InspectProblemsParams {
                period: None,
                problem_id: Some("prob-9001".into()),
                monitor_id: Some("mon-103".into()),
                downtime: None,
            }))
            .await
            .expect("inspect_problems");
        assert_ne!(probs.is_error, Some(true));

        let anom = server
            .get_anomaly_insights(Parameters(GetAnomalyInsightsParams { period: None }))
            .await
            .expect("get_anomaly_insights");
        assert_ne!(anom.is_error, Some(true));

        let sec = server
            .get_security_posture(Parameters(GetSecurityPostureParams {
                days_to_expiry: Some(30),
            }))
            .await
            .expect("get_security_posture");
        assert_ne!(sec.is_error, Some(true));

        let rank = server
            .get_performance_rankings(Parameters(GetPerformanceRankingsParams {
                monitor_id: None,
                monitor_type: Some("URL".into()),
                period: None,
                limit: Some(5),
                segment_type: None,
            }))
            .await
            .expect("get_performance_rankings");
        assert_ne!(rank.is_error, Some(true));

        let sla_exec = server
            .get_sla_executive_report(Parameters(GetSlaExecutiveReportParams {
                group_id: Some("grp_prod_web".into()),
                period: None,
            }))
            .await
            .expect("get_sla_executive_report");
        assert_ne!(sla_exec.is_error, Some(true));

        let org_ctx = server
            .get_org_context(Parameters(GetOrgContextParams {
                date: Some("2099-12-15".into()),
                monitor_id: Some("mon-103".into()),
            }))
            .await
            .expect("get_org_context");
        assert_ne!(org_ctx.is_error, Some(true));

        let disc = server
            .discover_site24x7_apis(Parameters(DiscoverSite24x7ApisParams {
                domain: Some("network".into()),
                query: None,
                method: None,
                operation_id: None,
                limit: Some(10),
            }))
            .await
            .expect("discover_site24x7_apis");
        assert_ne!(disc.is_error, Some(true));
        let disc_val: serde_json::Value =
            serde_json::from_str(&extract_text(&disc)).expect("disc json");
        assert_eq!(disc_val["total_catalog_operations"], 884);

        let exec_dry = server
            .execute_site24x7_api(Parameters(ExecuteSite24x7ApiParams {
                operation_id: "org.tags.create".into(),
                path_params: None,
                query_params: None,
                body: Some(serde_json::json!({"tag_name": "test"})),
                zaaid: None,
                dry_run: None,
                confirm: None,
            }))
            .await
            .expect("execute dry run");
        let exec_val: serde_json::Value =
            serde_json::from_str(&extract_text(&exec_dry)).expect("exec dry json");
        assert_eq!(exec_val["executed"], false);
        assert_eq!(exec_val["dry_run"], true);
    }

    #[tokio::test]
    async fn mcp_live_unauthenticated_returns_actionable_tool_error() {
        let auth = Arc::new(
            AuthManager::with_store(AppConfig::default(), Box::new(EmptyTokenStore))
                .expect("auth manager"),
        );
        let client =
            Site24x7Client::live_with_cache_path(auth, "https://www.site24x7.com/api", false, None)
                .expect("live non-interactive client");
        let server = Site24x7McpServer::new(Arc::new(Site24x7Service::new(client)));

        let res = server
            .list_monitors(Parameters(ListMonitorsParams::default()))
            .await
            .expect("returns tool result instead of rpc error");
        assert_eq!(res.is_error, Some(true));
        let msg = extract_text(&res);
        assert!(
            msg.contains("s247 auth login"),
            "expected 's247 auth login' instruction, got: {msg}"
        );
    }

    #[tokio::test]
    async fn mcp_discover_schema_enum_tokenized_search_and_invalid_domain_hint() {
        let server = mock_mcp_server();

        // Check tools/list JSON schema enum on discover_site24x7_apis.domain
        let tools = server.tool_router.list_all();
        let disc_tool = tools
            .iter()
            .find(|t| t.name == "discover_site24x7_apis")
            .expect("discover_site24x7_apis tool present");
        let props = disc_tool
            .input_schema
            .get("properties")
            .and_then(|v| v.as_object())
            .expect("properties object");
        let enum_vals = props
            .get("domain")
            .and_then(|v| v.get("enum"))
            .and_then(|v| v.as_array())
            .expect("domain enum array");
        assert_eq!(enum_vals.len(), 20);
        assert!(enum_vals.iter().any(|v| v == "aiops"));
        assert!(enum_vals.iter().any(|v| v == "org"));

        // Multi-word / boolean queries resolve real maintenance & on_call operations
        for q in [
            "maintenance windows on-call schedules",
            "maintenance or on-call",
        ] {
            let res = server
                .discover_site24x7_apis(Parameters(DiscoverSite24x7ApisParams {
                    query: Some(q.to_string()),
                    ..Default::default()
                }))
                .await
                .expect("discover query rpc ok");
            let val: serde_json::Value =
                serde_json::from_str(&extract_text(&res)).expect("valid json");
            assert!(
                val["returned"].as_u64().unwrap_or(0) > 0,
                "expected matches for '{q}', got {val}"
            );
            let ids: Vec<&str> = val["operations"]
                .as_array()
                .expect("operations")
                .iter()
                .filter_map(|o| o["id"].as_str())
                .collect();
            assert!(
                ids.iter().any(|id| id.contains("on_call_schedules"))
                    && ids.iter().any(|id| id.contains("maintenance")),
                "expected maintenance and on_call_schedules for '{q}', got {ids:?}"
            );
        }

        // Invalid domain returns returned=0 + actionable hint listing valid slugs
        let bad = server
            .discover_site24x7_apis(Parameters(DiscoverSite24x7ApisParams {
                domain: Some("maintenance".to_string()),
                ..Default::default()
            }))
            .await
            .expect("discover invalid domain rpc ok");
        let bad_val: serde_json::Value =
            serde_json::from_str(&extract_text(&bad)).expect("valid json");
        assert_eq!(bad_val["returned"], 0);
        let hint = bad_val["hint"].as_str().expect("hint present");
        assert!(hint.contains("Unknown domain 'maintenance'"));
        assert!(hint.contains("aiops"));
        assert!(hint.contains("org"));
    }

    #[tokio::test]
    async fn mcp_list_monitors_default_limit_20_pagination_and_tokenized_search() {
        use axum::{Json, Router, routing::get};
        use chrono::{Duration, Utc};
        use tokio::net::TcpListener;

        use crate::config::DataCenter;

        struct StaticTestStore(TokenBundle);
        impl TokenStore for StaticTestStore {
            fn load(&self) -> Result<Option<TokenBundle>, AppError> {
                Ok(Some(self.0.clone()))
            }
            fn save(&self, _bundle: &TokenBundle) -> Result<(), AppError> {
                Ok(())
            }
            fn delete(&self) -> Result<(), AppError> {
                Ok(())
            }
            fn backend_description(&self) -> String {
                "static-test".to_string()
            }
        }

        let mut raw_status_monitors = Vec::new();
        let mut raw_cfg_monitors = Vec::new();
        for i in 1..=25usize {
            let id = format!("7701200000000{i:04}");
            let (name, mtype, status, target) = if i == 15 {
                (
                    "SSL - quotes.joanathan.in".to_string(),
                    "SSL_CERT",
                    2,
                    "quotes.joanathan.in",
                )
            } else {
                (format!("Monitor-{i:02}"), "URL", 1, "https://example.com")
            };
            raw_status_monitors.push(serde_json::json!({
                "monitor_id": id,
                "name": name,
                "monitor_type": mtype,
                "status": status,
                "attribute_value": 100.0 + i as f64,
                "last_polled_time": "2026-12-16T10:00:00+0530",
                "duration": "1 Hrs",
                "group_ids": ["grp-1"],
            }));
            raw_cfg_monitors.push(serde_json::json!({
                "monitor_id": id,
                "display_name": name,
                "type": mtype,
                "website": target,
                "monitor_groups": ["grp-1"],
            }));
        }

        let status_body = serde_json::json!({
            "code": 0,
            "message": "success",
            "data": { "monitors": raw_status_monitors }
        });
        let cfg_body = serde_json::json!({
            "code": 0,
            "message": "success",
            "data": raw_cfg_monitors
        });
        let grp_body = serde_json::json!({
            "code": 0,
            "message": "success",
            "data": [{ "group_id": "grp-1", "display_name": "Prod" }]
        });

        let app = Router::new()
            .route(
                "/api/current_status",
                get({
                    let b = status_body.clone();
                    move || async move { Json(b) }
                }),
            )
            .route(
                "/api/monitors",
                get({
                    let b = cfg_body.clone();
                    move || async move { Json(b) }
                }),
            )
            .route(
                "/api/monitor_groups",
                get({
                    let b = grp_body.clone();
                    move || async move { Json(b) }
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr = listener.local_addr().expect("local addr");
        tokio::spawn(async move {
            axum::serve(listener, app).await.expect("serve test api");
        });

        let store = StaticTestStore(TokenBundle {
            access_token: "test-token".to_string(),
            refresh_token: "test-refresh".to_string(),
            expires_at: Utc::now() + Duration::seconds(3600),
            dc: DataCenter::In,
            scopes: vec!["Site24x7.Admin.Read".to_string()],
        });
        let auth =
            Arc::new(AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("auth"));
        let client =
            Site24x7Client::live_with_cache_path(auth, format!("http://{addr}/api"), false, None)
                .expect("client");
        let server = Site24x7McpServer::new(Arc::new(Site24x7Service::new(client)));

        // Default list_monitors -> limit=20, truncated=true, next_offset=20, compact entries
        let p1 = server
            .list_monitors(Parameters(ListMonitorsParams::default()))
            .await
            .expect("default list_monitors");
        let v1: serde_json::Value = serde_json::from_str(&extract_text(&p1)).expect("json p1");
        assert_eq!(v1["total_count"], 25);
        assert_eq!(v1["total_items"], 25);
        assert_eq!(v1["returned"], 20);
        assert_eq!(v1["offset"], 0);
        assert_eq!(v1["truncated"], true);
        assert_eq!(v1["next_offset"], 20);
        assert!(v1["hint"].as_str().unwrap_or("").contains("offset=20"));
        assert!(v1["items"][0].get("group_ids").is_none());
        assert!(v1["items"][0].get("last_polled").is_none());

        // Offset pagination second page -> remaining 5 items, truncated=false
        let p2 = server
            .list_monitors(Parameters(ListMonitorsParams {
                offset: Some(20),
                ..Default::default()
            }))
            .await
            .expect("offset 20");
        let v2: serde_json::Value = serde_json::from_str(&extract_text(&p2)).expect("json p2");
        assert_eq!(v2["returned"], 5);
        assert_eq!(v2["offset"], 20);
        assert_eq!(v2["truncated"], false);
        assert!(v2.get("next_offset").is_none());

        // Tokenized boolean search "SSL or quotes" matches SSL - quotes.joanathan.in
        let srch = server
            .list_monitors(Parameters(ListMonitorsParams {
                search: Some("SSL or quotes".to_string()),
                ..Default::default()
            }))
            .await
            .expect("search ssl or quotes");
        let vs: serde_json::Value = serde_json::from_str(&extract_text(&srch)).expect("json srch");
        assert_eq!(vs["total_count"], 1);
        assert_eq!(vs["items"][0]["name"], "SSL - quotes.joanathan.in");
    }
}
