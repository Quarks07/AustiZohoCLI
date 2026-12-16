use std::collections::HashSet;
use std::str::FromStr;
use std::sync::Arc;

use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock,
    GetPromptRequestParams, GetPromptResponse, Implementation, InitializeRequestParams,
    InitializeResult, ListPromptsResult, ListToolsResult, PaginatedRequestParams, Prompt,
    ResultType, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_router};
use serde::Serialize;

use crate::api::phase1_endpoints::parse_period_or_default;
use crate::api::{
    AvailabilitySortField, DashboardSortField, EventFilter, EventSortField, MonitorFilter,
    MonitorRecord, MonitorSortField, MonitorStatus, ReportPeriod, Site24x7Service, SortOrder,
};
use crate::catalog::{
    CatalogDomains, CatalogOperation, CatalogParam, catalog, filter_operations, find_operation,
    valid_domain_slugs,
};
use crate::error::AppError;

use super::params::{
    AnalyzeActivityChangesParams, AnalyzeOutagePatternsParams, ApplyItAutomationParams,
    AuditAlertingConfigParams, AuditItAutomationsParams, AuditMaintenanceParams,
    AvailabilityReportParams, DashboardOverviewParams, DiscoverSite24x7ApisParams,
    ExecuteSite24x7ApiParams, GetAnomalyInsightsParams, GetDependencyImpactParams,
    GetMonitorParams, GetOrgContextParams, GetPerformanceRankingsParams, GetSecurityPostureParams,
    GetSlaExecutiveReportParams, InspectProblemsParams, ListEventsParams, ListMonitorGroupsParams,
    ListMonitorsParams, MonitorTimelineParams, OutagesReportParams, PerformanceReportParams,
    PollLogsParams, PreviewItAutomationParams, RunFullRcaParams, SummaryReportParams,
    TriageSnapshotParams,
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
    pub(crate) tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
    cached_tools: Vec<Tool>,
    cached_prompts: Vec<Prompt>,
}

impl Site24x7McpServer {
    pub fn new(service: Arc<Site24x7Service>) -> Self {
        Self::with_modules(
            service,
            &[
                "core".to_string(),
                "aiops".to_string(),
                "security".to_string(),
                "reports".to_string(),
                "org".to_string(),
                "ops".to_string(),
            ],
        )
    }

    pub fn with_modules(service: Arc<Site24x7Service>, modules: &[String]) -> Self {
        let mut tool_router = Self::tool_router();
        let allow_all = modules.is_empty()
            || modules.iter().all(|m| m.trim().is_empty())
            || modules.iter().any(|m| m.trim().eq_ignore_ascii_case("all"));

        if !allow_all {
            let enabled: HashSet<String> = modules
                .iter()
                .map(|m| m.trim().to_ascii_lowercase())
                .filter(|m| !m.is_empty())
                .collect();
            for (tool_name, module_name) in TOOL_MODULES {
                if !enabled.contains(*module_name) {
                    tool_router.remove_route(tool_name);
                }
            }
        }

        let prompt_router = Self::prompt_router();
        let cached_tools = tool_router.list_all();
        let cached_prompts = prompt_router.list_all();

        Self {
            service,
            tool_router,
            prompt_router,
            cached_tools,
            cached_prompts,
        }
    }

    pub fn registered_tools(&self) -> Vec<Tool> {
        self.cached_tools.clone()
    }

    pub fn registered_prompts(&self) -> Vec<Prompt> {
        self.cached_prompts.clone()
    }
}

const TOOL_MODULES: &[(&str, &str)] = &[
    ("list_monitors", "core"),
    ("get_monitor", "core"),
    ("list_monitor_groups", "core"),
    ("get_dashboard_overview", "core"),
    ("list_events", "core"),
    ("get_triage_snapshot", "core"),
    ("get_monitor_timeline", "core"),
    ("get_availability_report", "reports"),
    ("get_performance_report", "reports"),
    ("get_summary_report", "reports"),
    ("get_outages_report", "reports"),
    ("get_poll_logs", "reports"),
    ("get_performance_rankings", "reports"),
    ("get_sla_executive_report", "reports"),
    ("analyze_outage_patterns", "aiops"),
    ("audit_alerting_config", "aiops"),
    ("audit_maintenance", "aiops"),
    ("get_dependency_impact", "aiops"),
    ("analyze_activity_changes", "aiops"),
    ("audit_it_automations", "aiops"),
    ("preview_it_automation", "aiops"),
    ("apply_it_automation", "aiops"),
    ("run_full_rca", "aiops"),
    ("inspect_problems", "aiops"),
    ("get_anomaly_insights", "aiops"),
    ("get_security_posture", "security"),
    ("get_org_context", "org"),
    ("discover_site24x7_apis", "ops"),
    ("execute_site24x7_api", "ops"),
];

#[tool_router]
impl Site24x7McpServer {
    #[tool(
        name = "list_monitors",
        description = "List Site24x7 monitors with compact status entries (default limit 20, max 100; filter via search/statuses/monitor_type/group/only_issues or paginate via offset).",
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

            let has_search = params
                .search
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty());
            let filter = MonitorFilter {
                statuses,
                monitor_type: params.monitor_type,
                group: params.group,
                search: params.search,
                only_issues: params.only_issues.unwrap_or(false),
            };
            let order = SortOrder::from_desc_flag(params.desc.unwrap_or(false));
            let sort_by = match params.sort_by.as_deref() {
                Some(col) => Some(MonitorSortField::from_str(col)?),
                None if has_search && order == SortOrder::Asc => None,
                None => Some(MonitorSortField::Status),
            };

            let limit = params.limit.unwrap_or(20).clamp(1, 100);
            let offset = params.offset.unwrap_or_else(|| {
                params
                    .page
                    .unwrap_or(1)
                    .saturating_sub(1)
                    .saturating_mul(limit)
            });

            let (all_records, cache_hit, fetched_at) = self
                .service
                .query_monitors(&filter, sort_by, order, params.refresh)
                .await?;
            let total_count = all_records.len();
            let items: Vec<MonitorRecord> = all_records
                .into_iter()
                .skip(offset)
                .take(limit)
                .map(slim_monitor_record)
                .collect();
            let returned = items.len();
            let next = offset.saturating_add(returned);
            let truncated = next < total_count;
            let next_offset = truncated.then_some(next);
            let hint = truncated.then(|| {
                format!(
                    "Showing {returned} of {total_count} monitors (offset={offset}). Filter with search/statuses/monitor_type/only_issues or pass offset={next} for the next page."
                )
            });

            let page = params.page.unwrap_or_else(|| (offset / limit) + 1);
            let total_pages = if total_count == 0 {
                0
            } else {
                total_count.div_ceil(limit)
            };

            Ok(McpListMonitorsResponse {
                items,
                total_count,
                returned,
                offset,
                truncated,
                next_offset,
                hint,
                page,
                limit,
                total_items: total_count,
                total_pages,
                cache_hit: Some(cache_hit),
                fetched_at: Some(fetched_at),
            })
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
        description = "Fetch min, average, max, and latest live metrics (response_time, CPU, memory) for a specific Site24x7 monitor ID or group ID. Only for live monitor telemetry—never use for offline SLA math or SRE definitions.",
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
        description = "DEFAULT ENTRYPOINT for live Site24x7 account health, outages, down/trouble overview, and NOC triage. Concurrently returns KPIs (p50/p95/p99 latency), failing monitors, slowest monitors, and latest events in 1 call.",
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

    #[tool(
        name = "inspect_problems",
        description = "List AIOps Problems and optionally fetch problem details/causal paths or native Site24x7 per-outage RCA (/monitors/rca).",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn inspect_problems(
        &self,
        Parameters(params): Parameters<InspectProblemsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period =
                parse_period_or_default(params.period.as_deref(), ReportPeriod::Last30Days)?;
            self.service
                .inspect_problems(
                    Some(period),
                    params.problem_id.as_deref(),
                    params.monitor_id.as_deref(),
                    params.downtime.as_deref(),
                )
                .await
        }
        .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_anomaly_insights",
        description = "Concurrently fetch anomaly summary report, likely/confirmed counts, and anomaly detection settings.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_anomaly_insights(
        &self,
        Parameters(params): Parameters<GetAnomalyInsightsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period =
                parse_period_or_default(params.period.as_deref(), ReportPeriod::Last7Days)?;
            self.service.get_anomaly_insights(Some(period)).await
        }
        .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_security_posture",
        description = "Concurrently audit SSL grades, FQDN cert/domain expiry, website defacement, RBL blocklists, and brand reputation in 1 call.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_security_posture(
        &self,
        Parameters(params): Parameters<GetSecurityPostureParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .get_security_posture(params.days_to_expiry)
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_performance_rankings",
        description = "Fetch Top-N & Bottom-N fleet rankings by monitor type, or monthly trend + busy-hours segmentation when monitor_id is provided.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_performance_rankings(
        &self,
        Parameters(params): Parameters<GetPerformanceRankingsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let default_period = if params
                .monitor_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
            {
                ReportPeriod::Last7Days
            } else {
                ReportPeriod::Last24Hours
            };
            let period = parse_period_or_default(params.period.as_deref(), default_period)?;
            self.service
                .get_performance_rankings(
                    params.monitor_id.as_deref(),
                    params.monitor_type.as_deref(),
                    Some(period),
                    params.limit,
                    params.segment_type,
                )
                .await
        }
        .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_sla_executive_report",
        description = "Concurrently fetch configured SLA policies and group SLA executive summary.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_sla_executive_report(
        &self,
        Parameters(params): Parameters<GetSlaExecutiveReportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = async {
            let period =
                parse_period_or_default(params.period.as_deref(), ReportPeriod::Last7Days)?;
            self.service
                .get_sla_executive_report(params.group_id.as_deref(), Some(period))
                .await
        }
        .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "get_org_context",
        description = "Concurrently fetch tags, configuration rules, users, status pages, dashboard views, IT automation logs, and optional monitor notes.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn get_org_context(
        &self,
        Parameters(params): Parameters<GetOrgContextParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let res = self
            .service
            .get_org_context(params.date.as_deref(), params.monitor_id.as_deref())
            .await;
        Ok(to_tool_result(res))
    }

    #[tool(
        name = "discover_site24x7_apis",
        description = "Search or inspect all 884 Site24x7 OpenAPI operations across 20 domain slugs using tokenized keywords (`query`) or `operation_id`.",
        annotations(read_only_hint = true, destructive_hint = false)
    )]
    pub async fn discover_site24x7_apis(
        &self,
        Parameters(params): Parameters<DiscoverSite24x7ApisParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let cat = catalog();
        if let Some(op_id) = params
            .operation_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let res = match find_operation(op_id, params.domain.as_deref()) {
                Some(op) => Ok(DiscoverOperationResponse {
                    operation: DiscoverCatalogOperation::from(op),
                    total_catalog_operations: cat.total_operations,
                }),
                None => Err(AppError::ResourceNotFound(format!(
                    "Catalog operation '{op_id}' not found."
                ))),
            };
            return Ok(to_tool_result(res));
        }

        let trimmed_domain = params
            .domain
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty());
        let invalid_domain =
            trimmed_domain.filter(|d| !cat.domains.contains_key_ignore_ascii_case(d));

        let matches = filter_operations(
            trimmed_domain,
            params.method.as_deref(),
            false,
            false,
            params.query.as_deref(),
        );
        let total_matches = matches.len();
        let limit = params.limit.unwrap_or(25).clamp(1, 100);
        let operations: Vec<DiscoverOpSummary> = matches
            .into_iter()
            .take(limit)
            .map(DiscoverOpSummary::from)
            .collect();
        let returned = operations.len();

        let hint = if let Some(bad_dom) = invalid_domain {
            let valid_domains = valid_domain_slugs();
            Some(format!(
                "Unknown domain '{bad_dom}'. Valid domain slugs: {}. Retry without `domain` or pick a valid slug above with a short keyword `query` (e.g. 'maintenance' or 'schedule').",
                valid_domains.join(", ")
            ))
        } else if total_matches == 0 {
            let valid_domains = valid_domain_slugs();
            Some(format!(
                "No operations matched. Try omitting `domain` or using shorter keyword(s) in `query` (e.g. 'maintenance', 'schedule', 'monitor'). Valid domain slugs: {}.",
                valid_domains.join(", ")
            ))
        } else {
            None
        };

        let body = DiscoverOpsResponse {
            domains: &cat.domains,
            hint,
            operations,
            returned,
            total_catalog_operations: cat.total_operations,
            total_matches,
        };
        Ok(to_tool_result(Ok(body)))
    }

    #[tool(
        name = "execute_site24x7_api",
        description = "Execute any of the 884 Site24x7 catalog operations with account compatibility alerts. POST/PUT/DELETE writes default to dry-run preview unless dry_run=false and confirm=true.",
        annotations(read_only_hint = false, destructive_hint = true)
    )]
    pub async fn execute_site24x7_api(
        &self,
        Parameters(params): Parameters<ExecuteSite24x7ApiParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let path_params = params.path_params.unwrap_or_default();
        let query_params = params.query_params.unwrap_or_default();
        let res = self
            .service
            .execute_catalog_operation(
                &params.operation_id,
                None,
                &path_params,
                &query_params,
                params.body.as_ref(),
                params.zaaid.as_deref(),
                params.dry_run,
                params.confirm,
            )
            .await;
        Ok(to_tool_result(res))
    }
}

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

    fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<InitializeResult, ErrorData>> + Send + '_ {
        context.peer.set_peer_info(request.clone());
        // Non-blocking background TLS 1.3 + HTTP/2 + Keychain warm-up (zero stale API calls).
        self.service.client().spawn_warmup();
        std::future::ready(self.negotiate_initialize(&request))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        self.tool_router.call(tcc).await
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        rmcp::handler::server::common::reject_cursor(request.as_ref())?;
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28);
        Ok(ListToolsResult {
            result_type: Some(ResultType::COMPLETE),
            tools: self.cached_tools.clone(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Public),
        })
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router.get(name).cloned()
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let prompt_context = rmcp::handler::server::prompt::PromptContext::new(
            self,
            request.name,
            request.arguments,
            context,
        );
        self.prompt_router.get_prompt(prompt_context).await
    }

    async fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        rmcp::handler::server::common::reject_cursor(request.as_ref())?;
        let supports_cache_hints = context
            .protocol_version()
            .is_some_and(|version| version >= rmcp::model::ProtocolVersion::V_2026_07_28);
        Ok(ListPromptsResult {
            result_type: Some(ResultType::COMPLETE),
            prompts: self.cached_prompts.clone(),
            meta: None,
            next_cursor: None,
            ttl_ms: supports_cache_hints.then_some(0),
            cache_scope: supports_cache_hints.then_some(CacheScope::Public),
        })
    }
}

// Field order matches serde_json::Map (BTreeMap alphabetical) for byte-identical JSON without Value trees.
#[derive(Serialize)]
struct DiscoverCatalogOperation {
    account_requirement: &'static str,
    domain: &'static str,
    has_body: bool,
    id: &'static str,
    is_write: bool,
    method: &'static str,
    path: &'static str,
    path_params: &'static [CatalogParam],
    query_params: &'static [CatalogParam],
    required_scopes: &'static [&'static str],
    summary: &'static str,
}

impl From<&'static CatalogOperation> for DiscoverCatalogOperation {
    fn from(op: &'static CatalogOperation) -> Self {
        Self {
            account_requirement: op.account_requirement,
            domain: op.domain,
            has_body: op.has_body,
            id: op.id,
            is_write: op.is_write,
            method: op.method,
            path: op.path,
            path_params: op.path_params,
            query_params: op.query_params,
            required_scopes: op.required_scopes,
            summary: op.summary,
        }
    }
}

#[derive(Serialize)]
struct DiscoverOperationResponse {
    operation: DiscoverCatalogOperation,
    total_catalog_operations: usize,
}

#[derive(Serialize)]
struct DiscoverOpSummary {
    account_requirement: &'static str,
    domain: &'static str,
    id: &'static str,
    is_write: bool,
    method: &'static str,
    path: &'static str,
    summary: &'static str,
}

impl From<&'static CatalogOperation> for DiscoverOpSummary {
    fn from(op: &'static CatalogOperation) -> Self {
        Self {
            account_requirement: op.account_requirement,
            domain: op.domain,
            id: op.id,
            is_write: op.is_write,
            method: op.method,
            path: op.path,
            summary: op.summary,
        }
    }
}

#[derive(Serialize)]
struct DiscoverOpsResponse<'a> {
    domains: &'a CatalogDomains,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    operations: Vec<DiscoverOpSummary>,
    returned: usize,
    total_catalog_operations: usize,
    total_matches: usize,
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

#[derive(Serialize)]
struct McpListMonitorsResponse {
    items: Vec<MonitorRecord>,
    total_count: usize,
    returned: usize,
    offset: usize,
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    page: usize,
    limit: usize,
    total_items: usize,
    total_pages: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_hit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fetched_at: Option<String>,
}

fn slim_monitor_record(mut record: MonitorRecord) -> MonitorRecord {
    record.last_polled = None;
    record.duration = None;
    record.group_ids.clear();
    record.group_names.clear();
    record.target = None;
    record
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
