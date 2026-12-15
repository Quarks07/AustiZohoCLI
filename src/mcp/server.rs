use std::str::FromStr;
use std::sync::Arc;

use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, prompt_handler, tool, tool_handler, tool_router};
use serde::Serialize;

use crate::api::{
    AvailabilitySortField, DashboardSortField, EventFilter, EventSortField, MonitorFilter,
    MonitorSortField, MonitorStatus, ReportPeriod, Site24x7Service, SortOrder,
};
use crate::error::AppError;

use super::params::{
    AnalyzeActivityChangesParams, AnalyzeOutagePatternsParams, ApplyItAutomationParams,
    AuditAlertingConfigParams, AuditItAutomationsParams, AuditMaintenanceParams,
    AvailabilityReportParams, DashboardOverviewParams, GetDependencyImpactParams, GetMonitorParams,
    ListEventsParams, ListMonitorGroupsParams, ListMonitorsParams, MonitorTimelineParams,
    OutagesReportParams, PerformanceReportParams, PollLogsParams, PreviewItAutomationParams,
    RunFullRcaParams, SummaryReportParams, TriageSnapshotParams,
};

const SERVER_INSTRUCTIONS: &str = "Query Site24x7 monitors, NOC health dashboards, paginated \
events and active alarms, outage history, availability/performance/summary/poll-log reports, and \
6-part AIOps Root Cause Analysis (dependencies, outage patterns, alerting audit, activity change \
attribution, maintenance audit, and IT Automation audit/remediation). Prefer `run_full_rca` for \
one-shot full-monitor RCA, `get_triage_snapshot` for NOC triage, use `preview_it_automation` \
(read-only) for dry-run previews, and NEVER call `apply_it_automation` with `dry_run=false` + \
`confirm=true` without explicit user approval.";

/// MCP server exposing Site24x7 observability operations over stdio JSON-RPC.
#[derive(Clone)]
pub struct Site24x7McpServer {
    service: Arc<Site24x7Service>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

impl Site24x7McpServer {
    pub fn new(service: Arc<Site24x7Service>) -> Self {
        Self {
            service,
            tool_router: Self::tool_router(),
            prompt_router: Self::prompt_router(),
        }
    }

    pub fn registered_tools(&self) -> Vec<rmcp::model::Tool> {
        self.tool_router.list_all()
    }

    pub fn registered_prompts(&self) -> Vec<rmcp::model::Prompt> {
        self.prompt_router.list_all()
    }
}

#[tool_router]
impl Site24x7McpServer {
    #[tool(
        name = "list_monitors",
        description = "List Site24x7 monitors with live operational status, response times, and optional filtering, sorting, and pagination.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn list_monitors(
        &self,
        Parameters(params): Parameters<ListMonitorsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let mut statuses = Vec::new();
            if let Some(raw_statuses) = params.statuses {
                for s in raw_statuses {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        statuses.push(MonitorStatus::from_str(trimmed)?);
                    }
                }
            }

            let filter = MonitorFilter {
                statuses,
                monitor_type: params.monitor_type,
                group: params.group,
                search: params.search,
                only_issues: params.only_issues.unwrap_or(false),
            };
            let sort_by = match params.sort_by.as_deref() {
                Some(col) => MonitorSortField::from_str(col)?,
                None => MonitorSortField::Status,
            };
            let order = SortOrder::from_desc_flag(params.desc.unwrap_or(false));
            let page = params.page.unwrap_or(1);
            let limit = params.limit.unwrap_or(25);

            self.service
                .list_monitors(&filter, sort_by, order, page, limit, params.refresh)
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_monitor",
        description = "Get detailed live status, configuration, polling locations, and raw attributes for a single Site24x7 monitor by ID or display name.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_monitor(
        &self,
        Parameters(params): Parameters<GetMonitorParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self.service.get_monitor(&params.id_or_name).await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "list_monitor_groups",
        description = "List all Site24x7 monitor groups along with total, up, down, trouble, critical, and maintenance monitor counts.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn list_monitor_groups(
        &self,
        Parameters(params): Parameters<ListMonitorGroupsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self.service.list_monitor_groups(params.refresh).await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_dashboard_overview",
        description = "Get an operations dashboard summary of Site24x7 monitor health with p50/p95/p99 latency percentiles and outliers, or grouped by monitor group or type.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_dashboard_overview(
        &self,
        Parameters(params): Parameters<DashboardOverviewParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let mode = params
            .group_by
            .as_deref()
            .unwrap_or("overview")
            .trim()
            .to_ascii_lowercase();

        match mode.as_str() {
            "overview" | "" => {
                let res = self
                    .service
                    .get_dashboard_overview(
                        params.only_issues.unwrap_or(false),
                        params.group.as_deref(),
                        params.refresh,
                    )
                    .await;
                Ok(to_tool_result(res))
            }
            "group" => {
                let res = async {
                    let (sort_by, order) = match params.sort_by.as_deref() {
                        Some(col) => (
                            DashboardSortField::from_str(col)?,
                            SortOrder::from_desc_flag(params.desc.unwrap_or(false)),
                        ),
                        None => (DashboardSortField::Down, SortOrder::Desc),
                    };
                    self.service.get_dashboard_by_group(sort_by, order).await
                }
                .await;
                Ok(to_tool_result(res))
            }
            "type" => {
                let res = async {
                    let (sort_by, order) = match params.sort_by.as_deref() {
                        Some(col) => (
                            DashboardSortField::from_str(col)?,
                            SortOrder::from_desc_flag(params.desc.unwrap_or(false)),
                        ),
                        None => (DashboardSortField::Down, SortOrder::Desc),
                    };
                    self.service.get_dashboard_by_type(sort_by, order).await
                }
                .await;
                Ok(to_tool_result(res))
            }
            other => Ok(app_error_result(&AppError::InvalidArgument(format!(
                "Invalid group_by '{other}'. Expected 'overview', 'group', or 'type'."
            )))),
        }
    }

    #[tool(
        name = "list_events",
        description = "List paginated Site24x7 events, status changes, and alarms matching the Events view (?page=1&limit=25).",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn list_events(
        &self,
        Parameters(params): Parameters<ListEventsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        if params.only_active_alarms.unwrap_or(false) {
            let res = self.service.list_alarms().await;
            return Ok(to_tool_result(res));
        }

        let res = async {
            let severities = params
                .severities
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let period = params
                .period
                .as_deref()
                .map(ReportPeriod::from_str)
                .transpose()?;
            let filter = EventFilter {
                severities,
                monitor: params.monitor,
                period,
            };
            let sort_by = match params.sort_by.as_deref() {
                Some(col) => EventSortField::from_str(col)?,
                None => EventSortField::Time,
            };
            let order = SortOrder::from_desc_flag(params.desc.unwrap_or(true));
            let page = params.page.unwrap_or(1);
            let limit = params.limit.unwrap_or(25);

            self.service
                .list_events(&filter, sort_by, order, page, limit, params.refresh)
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_availability_report",
        description = "Fetch uptime percentage, downtime duration, outage count, MTTR, MTBF, and deterministic SLA breach/margin stats for a monitor or group.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_availability_report(
        &self,
        Parameters(params): Parameters<AvailabilityReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let target = resolve_exclusive_target(params.monitor_id, params.group_id)?;
            let period = ReportPeriod::from_str(params.period.as_deref().unwrap_or("7d"))?;
            let sort_by = match params.sort_by.as_deref() {
                Some(col) => AvailabilitySortField::from_str(col)?,
                None => AvailabilitySortField::Availability,
            };
            let order = SortOrder::from_desc_flag(params.desc.unwrap_or(false));
            self.service
                .get_availability_report(&target, period, sort_by, order, params.sla_target)
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_performance_report",
        description = "Fetch min, average, max, and latest performance metrics (e.g. response_time, CPU, memory) for a monitor or monitor group.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_performance_report(
        &self,
        Parameters(params): Parameters<PerformanceReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let target = resolve_exclusive_target(params.monitor_id, params.group_id)?;
            let period = ReportPeriod::from_str(params.period.as_deref().unwrap_or("24h"))?;
            self.service
                .get_performance_report(&target, params.attribute.as_deref(), period)
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_summary_report",
        description = "Fetch a combined executive summary report (availability, outages, and response time stats) for a single monitor.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_summary_report(
        &self,
        Parameters(params): Parameters<SummaryReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period = ReportPeriod::from_str(params.period.as_deref().unwrap_or("24h"))?;
            self.service
                .get_summary_report(&params.monitor_id, period)
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_outages_report",
        description = "List outages with start/end times, duration, status, and reason for a specific monitor or aggregated across affected monitors.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_outages_report(
        &self,
        Parameters(params): Parameters<OutagesReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period = ReportPeriod::from_str(params.period.as_deref().unwrap_or("7d"))?;
            let desc = params.desc.unwrap_or(true);
            let page = params.page.unwrap_or(1);
            let limit = params.limit.unwrap_or(25);
            self.service
                .list_outages(
                    params.monitor_id.as_deref(),
                    Some(period),
                    desc,
                    page,
                    limit,
                )
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_poll_logs",
        description = "Fetch recent per-location poll check logs and response times for a single Site24x7 monitor.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_poll_logs(
        &self,
        Parameters(params): Parameters<PollLogsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = params.limit.unwrap_or(25);
        let res = self
            .service
            .get_poll_logs(&params.monitor_id, params.date.as_deref(), limit)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_triage_snapshot",
        description = "One-shot NOC triage snapshot: concurrently fetches dashboard KPIs (with p50/p95/p99 latency percentiles and outliers), failing monitors, slowest monitors, and latest events while hitting /current_status at most once.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_triage_snapshot(
        &self,
        Parameters(params): Parameters<TriageSnapshotParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .get_triage_snapshot(params.limit, params.events_limit, params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_monitor_timeline",
        description = "One-shot incident timeline for a monitor: concurrently fetches monitor configuration details, events, outage history, and recent poll logs via tokio::join!, capturing partial sub-endpoint errors in `warnings`.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_monitor_timeline(
        &self,
        Parameters(params): Parameters<MonitorTimelineParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period = ReportPeriod::from_str(params.period.as_deref().unwrap_or("24h"))?;
            let logs_limit = params.logs_limit.unwrap_or(10);
            self.service
                .get_monitor_timeline(
                    &params.monitor_id,
                    period,
                    logs_limit,
                    params.date.as_deref(),
                    params.refresh,
                )
                .await
        }
        .await;

        Ok(to_tool_result(res))
    }

    #[tool(
        name = "analyze_outage_patterns",
        description = "Analyze 30-90 day outage history for a monitor (MTTR, MTBF, recurring hour/weekday clusters, flapping episodes, and ±5m cascading correlations with auto-discovered or explicit dependent monitors).",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn analyze_outage_patterns(
        &self,
        Parameters(params): Parameters<AnalyzeOutagePatternsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let deps = params.dependent_monitor_ids.unwrap_or_default();
        let res = self
            .service
            .analyze_outage_patterns(
                &params.monitor_id,
                &deps,
                params.days,
                params.include_dependents,
                params.refresh,
            )
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "audit_alerting_config",
        description = "Audit threshold profiles, notification profiles, user groups, third-party integrations, and cross-reference outages against Alert Logs for missed alerts.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn audit_alerting_config(
        &self,
        Parameters(params): Parameters<AuditAlertingConfigParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .audit_alerting_config(params.monitor_id.as_deref(), params.days, params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "audit_maintenance",
        description = "Audit active, upcoming, recurring, and stale maintenance windows against outages and alert logs, emitting ATTACH_TO_EXISTING / MODIFY_WINDOW / DELETE_STALE / CREATE_NEW recommendations.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn audit_maintenance(
        &self,
        Parameters(params): Parameters<AuditMaintenanceParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .audit_maintenance(params.monitor_id.as_deref(), params.days, params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_dependency_impact",
        description = "Discover upstream/downstream dependent monitors across Cloud/K8s/Server dependency_tree, APM service_maps, and Network layer2_map (with ADDM placeholder) and compute live blast radius.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_dependency_impact(
        &self,
        Parameters(params): Parameters<GetDependencyImpactParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .get_dependency_impact(&params.monitor_id, params.source.as_deref(), params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "analyze_activity_changes",
        description = "Correlate internal Site24x7 Audit Logs, Infrastructure Events, and conditional Azure Activity Logs (Azure monitors only) against incident timestamps for INTERNAL_OUR_END / EXTERNAL_END attribution.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn analyze_activity_changes(
        &self,
        Parameters(params): Parameters<AnalyzeActivityChangesParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .analyze_activity_changes(&params.monitor_id, params.hours, params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "audit_it_automations",
        description = "Read-only audit of Site24x7 IT Automations for a monitor: lists mapped/applicable automations, zero-monitor unmapped org automations, and missing KB-recommended automation templates.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn audit_it_automations(
        &self,
        Parameters(params): Parameters<AuditItAutomationsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .audit_it_automations(&params.monitor_id, params.refresh)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "preview_it_automation",
        description = "Read-only dry-run preview of creating or reusing an IT Automation and mapping it onto destination_monitor_ids. Executes ZERO HTTP writes and always returns planned requests for review.",
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true
        )
    )]
    pub async fn preview_it_automation(
        &self,
        Parameters(params): Parameters<PreviewItAutomationParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .apply_it_automation(
                &params.mode,
                &params.destination_monitor_ids,
                params.automation_id.as_deref(),
                params.name.as_deref(),
                params.action_type.as_deref(),
                params.config.as_ref(),
                Some(true),
                Some(false),
            )
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "apply_it_automation",
        description = "Create a new IT Automation or reuse an existing automation_id and map it onto destination_monitor_ids via GET -> merge -> PUT. SAFETY GUARDRAIL: performs ZERO HTTP writes unless dry_run=false AND confirm=true; prefer preview_it_automation for read-only previews.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    pub async fn apply_it_automation(
        &self,
        Parameters(params): Parameters<ApplyItAutomationParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .apply_it_automation(
                &params.mode,
                &params.destination_monitor_ids,
                params.automation_id.as_deref(),
                params.name.as_deref(),
                params.action_type.as_deref(),
                params.config.as_ref(),
                params.dry_run,
                params.confirm,
            )
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "run_full_rca",
        description = "Master parallel AIOps RCA orchestrator: discovers dependencies + blast radius, then concurrently runs 30-90d outage patterns, alerting audit, activity/change attribution, maintenance audit, and IT Automation audit in 1 single tool call.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn run_full_rca(
        &self,
        Parameters(params): Parameters<RunFullRcaParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .run_full_rca(
                &params.monitor_id,
                params.days,
                params.activity_hours,
                params.refresh,
            )
            .await;
        Ok(to_tool_result(res))
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
impl ServerHandler for Site24x7McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new("s247", env!("CARGO_PKG_VERSION")))
        .with_instructions(SERVER_INSTRUCTIONS)
    }
}

fn resolve_exclusive_target(
    monitor_id: Option<String>,
    group_id: Option<String>,
) -> Result<String, AppError> {
    let monitor = monitor_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let group = group_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    match (monitor, group) {
        (Some(m), None) => Ok(m),
        (None, Some(g)) => Ok(g),
        (Some(_), Some(_)) | (None, None) => Err(AppError::InvalidArgument(
            "Provide exactly one of 'monitor_id' or 'group_id' (mutually exclusive).".to_string(),
        )),
    }
}

fn to_tool_result<T: Serialize>(result: Result<T, AppError>) -> CallToolResult {
    match result {
        Ok(value) => match serde_json::to_string(&value) {
            Ok(json) => CallToolResult::success(vec![ContentBlock::text(json)]),
            Err(err) => CallToolResult::error(vec![ContentBlock::text(format!(
                "Failed to serialize tool response: {err}"
            ))]),
        },
        Err(err) => app_error_result(&err),
    }
}

fn app_error_result(err: &AppError) -> CallToolResult {
    let message = match err {
        AppError::NotAuthenticated => {
            "Not authenticated with Site24x7. Please ask the user to run 's247 auth login' in their terminal, then retry."
                .to_string()
        }
        other => other.to_string(),
    };
    CallToolResult::error(vec![ContentBlock::text(message)])
}
