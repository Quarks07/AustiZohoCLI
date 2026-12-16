use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{GetPromptResult, PromptMessage, Role};
use rmcp::{ErrorData, prompt, prompt_router};
use schemars::JsonSchema;
use serde::Deserialize;

use super::params::{
    deserialize_opt_bool, deserialize_opt_string, deserialize_opt_string_vec, deserialize_opt_u32,
    deserialize_opt_usize,
};
use super::server::Site24x7McpServer;

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct OverviewPromptArgs {
    /// Optional monitor group ID or name to scope the overview.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct GroupSortPromptArgs {
    /// Sort column: name, total, up, down, trouble, health_pct, response_time.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct MonitorsPromptArgs {
    /// Filter by statuses (comma-separated or array), e.g. down,trouble.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub statuses: Option<Vec<String>>,

    /// Filter by monitor type (URL, RESTAPI, SERVER, SSL_CERT, DNS, PORT).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_type: Option<String>,

    /// Filter by monitor group ID or display name.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group: Option<String>,

    /// Substring search across monitor name, ID, target, or outage reason.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub search: Option<String>,

    /// Sort column: name, status, type, response_time, last_polled, group.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub sort_by: Option<String>,

    /// Sort descending when true.
    #[serde(default, deserialize_with = "deserialize_opt_bool")]
    pub desc: Option<bool>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct SlowPromptArgs {
    /// Number of slowest monitors to show (default 10).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MonitorIdPromptArgs {
    /// Monitor ID (e.g. mon-103) or case-insensitive display name.
    pub id_or_name: String,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct EventsPromptArgs {
    /// 1-indexed page number (default 1).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub page: Option<usize>,

    /// Events per page (default 25).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,

    /// Filter by severities: down, critical, trouble, up, maintenance.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub severities: Option<Vec<String>>,

    /// Time window filter: 1h, 6h, 12h, 24h, today, yesterday, 7d, 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct OutagesPromptArgs {
    /// Optional monitor ID or name (omit to aggregate across affected monitors).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Reporting period: 1h, 6h, 12h, 24h, today, yesterday, 7d (default), 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AvailabilityPromptArgs {
    /// Monitor ID/name or monitor group ID (e.g. grp_prod_web, 77012000000004538, or mon-103).
    pub target_id: String,

    /// Optional explicit target type: 'monitor' or 'group' (auto-detected if omitted).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub target_type: Option<String>,

    /// Reporting period: 1h, 6h, 12h, 24h, today, yesterday, 7d (default), 30d.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SlaPromptArgs {
    /// Target monitor group ID or display name (e.g. grp_core_api).
    pub group_id: String,

    /// Reporting period (default '30d').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PerformancePromptArgs {
    /// Monitor ID/name or monitor group ID (e.g. grp_core_api, 77012000000004538, or mon-103).
    pub target_id: String,

    /// Optional explicit target type: 'monitor' or 'group' (auto-detected if omitted).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub target_type: Option<String>,

    /// Performance attribute name (default 'response_time').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub attribute: Option<String>,

    /// Reporting period (default '24h').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SummaryPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Reporting period (default '24h').
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct LogsPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Optional date in YYYY-MM-DD format (defaults to today in local time).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub date: Option<String>,

    /// Maximum poll log entries to fetch (default 25).
    #[serde(default, deserialize_with = "deserialize_opt_usize")]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct OutagePatternsPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Optional dependent monitor IDs/names for cascading failure correlation.
    #[serde(default, deserialize_with = "deserialize_opt_string_vec")]
    pub dependent_monitor_ids: Option<Vec<String>>,

    /// Lookback days (30..=90, default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct RcaScopePromptArgs {
    /// Optional monitor ID or name (omit for account-wide audit).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Lookback days (default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DepsPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Optional dependency source: 'auto' (default), 'cloud', 'k8s', 'server', 'apm', or 'network'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ActivityPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Lookback window in hours (1..=720, default 24).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub hours: Option<u32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AutomationPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Optional action mode: 'audit' (default), 'reuse', or 'create'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub mode: Option<String>,

    /// Optional existing automation ID to preview mapping for when mode='reuse'.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub automation_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FullRcaPromptArgs {
    /// Target monitor ID or name.
    pub monitor_id: String,

    /// Outage/alerting/maintenance lookback window in days (30..=90, default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days: Option<u32>,

    /// Activity log lookback window in hours (1..=720, default 24).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub activity_hours: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct ProblemsPromptArgs {
    /// Period (default 30d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,

    /// Optional problem ID for detailed causal paths.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub problem_id: Option<String>,

    /// Optional monitor ID or name for native Site24x7 outage RCA.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct AnomaliesPromptArgs {
    /// Period (default 7d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct SecurityPromptArgs {
    /// Expiry alert threshold in days (default 30).
    #[serde(default, deserialize_with = "deserialize_opt_u32")]
    pub days_to_expiry: Option<u32>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct RankingsPromptArgs {
    /// Optional monitor ID or name for trend + busy-hours analysis.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,

    /// Monitor type for Top-N / Bottom-N fleet ranking (default URL).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_type: Option<String>,

    /// Period (default 24h for rankings, 7d for busy-hours).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct SlaExecPromptArgs {
    /// Optional monitor group ID or name.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub group_id: Option<String>,

    /// Period (default 7d).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub period: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct OrgPromptArgs {
    /// Optional YYYY-MM-DD date for IT automation logs.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub date: Option<String>,

    /// Optional monitor ID or name to include monitor notes.
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub monitor_id: Option<String>,
}

#[derive(Debug, Default, Clone, Deserialize, JsonSchema)]
pub struct ApiExplorerPromptArgs {
    /// Domain or keyword to discover operations (e.g. network, cloud, msp, servers).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub domain: Option<String>,

    /// Search keyword (e.g. suspend, azure, poller).
    #[serde(default, deserialize_with = "deserialize_opt_string")]
    pub query: Option<String>,
}

#[prompt_router(vis = "pub(super)")]
impl Site24x7McpServer {
    // -----------------------------------------------------------------------
    // Dashboards (5)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "overview",
        description = "Executive Site24x7 dashboard KPI overview with failing and slowest monitors"
    )]
    pub async fn prompt_overview(
        &self,
        Parameters(args): Parameters<OverviewPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let scope = args
            .group
            .as_deref()
            .map(|g| format!(" with `group=\"{g}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call the Site24x7 MCP tool `get_dashboard_overview` (`group_by=\"overview\"`{scope}).\n\
             Present:\n\
             1. A compact KPI summary table (Total, Up, Down, Trouble, Critical, Maintenance, Health %, Avg Response Time).\n\
             2. A Markdown table of failing monitors (Monitor ID, Name, Type, Status, Response Time, Duration, Outage Reason).\n\
             3. A Markdown table of the top slowest monitors."
        );
        Ok(prompt_result("Site24x7 Dashboard Overview", text))
    }

    #[prompt(
        name = "triage",
        description = "One-command NOC incident triage: dashboard overview + percentiles/outliers + failing monitors + latest 5 events"
    )]
    pub async fn prompt_triage(&self) -> Result<GetPromptResult, ErrorData> {
        let text = "Call `get_triage_snapshot` (`events_limit=5`, `limit=10`) in **1 single tool call**.\n\n\
            Synthesize a crisp NOC triage report with:\n\
            - Health KPI summary line (including `p50`/`p95`/`p99` response time percentiles and outlier count)\n\
            - Impacted monitors table sorted by response time descending\n\
            - Latest 5 events table\n\
            - Recommended next drill-down (`/s247-timeline <monitor_id>`)."
            .to_string();
        Ok(prompt_result("Site24x7 NOC Incident Triage", text))
    }

    #[prompt(
        name = "noc",
        description = "NOC screen filtered strictly to unhealthy/impacted monitors"
    )]
    pub async fn prompt_noc(
        &self,
        Parameters(args): Parameters<OverviewPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let group_arg = args
            .group
            .as_deref()
            .map(|g| format!(", `group=\"{g}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call these Site24x7 MCP tools:\n\
             1. `get_dashboard_overview` (`group_by=\"overview\"`, `only_issues=true`{group_arg})\n\
             2. `list_monitors` (`only_issues=true`, `sort_by=\"status\"`, `desc=false`{group_arg})\n\n\
             Render a dense NOC issue table sorted by urgency (Down > Critical > Trouble > ConfigError) with Monitor ID, Name, Type, Status, Response Time, Duration, and Outage Reason."
        );
        Ok(prompt_result("Site24x7 NOC Issues View", text))
    }

    #[prompt(
        name = "groups",
        description = "Dashboard health rollup grouped by monitor group"
    )]
    pub async fn prompt_groups(
        &self,
        Parameters(args): Parameters<GroupSortPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let sort_by = args.sort_by.as_deref().unwrap_or("down");
        let desc = args.desc.unwrap_or(true);
        let text = format!(
            "Call `get_dashboard_overview` with `group_by=\"group\"`, `sort_by=\"{sort_by}\"`, `desc={desc}`.\n\
             Present a Markdown table with Group ID, Group Name, Total, Up, Down, Trouble, Critical, Maintenance, Health %, and Avg Response Time."
        );
        Ok(prompt_result("Site24x7 Dashboard by Group", text))
    }

    #[prompt(
        name = "types",
        description = "Dashboard health rollup grouped by monitor type"
    )]
    pub async fn prompt_types(
        &self,
        Parameters(args): Parameters<GroupSortPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let sort_by = args.sort_by.as_deref().unwrap_or("down");
        let desc = args.desc.unwrap_or(true);
        let text = format!(
            "Call `get_dashboard_overview` with `group_by=\"type\"`, `sort_by=\"{sort_by}\"`, `desc={desc}`.\n\
             Present a Markdown table with Monitor Type, Total, Up, Down, Trouble, Critical, Maintenance, Health %, and Avg Response Time."
        );
        Ok(prompt_result("Site24x7 Dashboard by Type", text))
    }

    // -----------------------------------------------------------------------
    // Monitors (4)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "monitors",
        description = "List Site24x7 monitors with optional status, type, group, search, and sort filters"
    )]
    pub async fn prompt_monitors(
        &self,
        Parameters(args): Parameters<MonitorsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let mut tool_args = Vec::new();
        if let Some(statuses) = args.statuses {
            tool_args.push(format!("`statuses={statuses:?}`"));
        }
        if let Some(ty) = args.monitor_type {
            tool_args.push(format!("`monitor_type=\"{ty}\"`"));
        }
        if let Some(grp) = args.group {
            tool_args.push(format!("`group=\"{grp}\"`"));
        }
        if let Some(search) = args.search {
            tool_args.push(format!("`search=\"{search}\"`"));
        }
        if let Some(sort_by) = args.sort_by {
            tool_args.push(format!("`sort_by=\"{sort_by}\"`"));
        }
        if let Some(desc) = args.desc {
            tool_args.push(format!("`desc={desc}`"));
        }
        let arg_str = if tool_args.is_empty() {
            "default parameters (`page=1`, `limit=25`)".to_string()
        } else {
            tool_args.join(", ")
        };
        let text = format!(
            "Call `list_monitors` with {arg_str}.\n\
             Display a clean Markdown table with Monitor ID, Name, Type, Status, Response Time (ms), Duration, Groups, and Target, plus pagination totals."
        );
        Ok(prompt_result("Site24x7 Monitors Inventory", text))
    }

    #[prompt(
        name = "down",
        description = "List all Down, Critical, and Trouble monitors sorted by response time descending"
    )]
    pub async fn prompt_down(&self) -> Result<GetPromptResult, ErrorData> {
        let text = "Call `list_monitors` with `statuses=[\"down\",\"critical\",\"trouble\"]`, `sort_by=\"response_time\"`, `desc=true`.\n\
            Render a Markdown table highlighting each impacted monitor's ID, Name, Type, Status, Response Time, Duration, Groups, and Outage Reason."
            .to_string();
        Ok(prompt_result("Site24x7 Unhealthy Monitors", text))
    }

    #[prompt(
        name = "slow",
        description = "Rank top slowest monitors by response time descending"
    )]
    pub async fn prompt_slow(
        &self,
        Parameters(args): Parameters<SlowPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let limit = args.limit.unwrap_or(10);
        let text = format!(
            "Call `list_monitors` with `sort_by=\"response_time\"`, `desc=true`, `limit={limit}`, `page=1`.\n\
             Render a Markdown table showing Monitor ID, Name, Type, Status, Response Time (ms), and Target."
        );
        Ok(prompt_result("Site24x7 Slowest Monitors", text))
    }

    #[prompt(
        name = "monitor",
        description = "Inspect live status, target, polling locations, and configuration for one monitor"
    )]
    pub async fn prompt_monitor(
        &self,
        Parameters(args): Parameters<MonitorIdPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let text = format!(
            "Call `get_monitor` with `id_or_name=\"{}\"`.\n\
             Display a structured key-value summary table covering Monitor ID, Name, Type, Status, Response Time, Target, Groups, Poll Frequency, Timeout, Locations, Last Polled, Duration, and Outage Reason.",
            args.id_or_name
        );
        Ok(prompt_result("Site24x7 Monitor Detail", text))
    }

    // -----------------------------------------------------------------------
    // Events (4)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "events",
        description = "Paginated Site24x7 events feed with optional severity and period filters"
    )]
    pub async fn prompt_events(
        &self,
        Parameters(args): Parameters<EventsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let page = args.page.unwrap_or(1);
        let limit = args.limit.unwrap_or(25);
        let mut parts = vec![
            format!("`page={page}`"),
            format!("`limit={limit}`"),
            "`desc=true`".to_string(),
        ];
        if let Some(sevs) = args.severities {
            parts.push(format!("`severities={sevs:?}`"));
        }
        if let Some(period) = args.period {
            parts.push(format!("`period=\"{period}\"`"));
        }
        let text = format!(
            "Call `list_events` with {}.\n\
             Format the results as a Markdown table (Timestamp, Monitor, Severity, Event Type, Duration, Location, Reason) and include the page/total count.",
            parts.join(", ")
        );
        Ok(prompt_result("Site24x7 Events Feed", text))
    }

    #[prompt(
        name = "alarms",
        description = "List currently active Down, Critical, and Trouble alarms"
    )]
    pub async fn prompt_alarms(&self) -> Result<GetPromptResult, ErrorData> {
        let text = "Call `list_events` with `only_active_alarms=true`.\n\
            Present all active alarms in a Markdown table (Monitor ID, Monitor Name, Type, Severity, Duration, Location, Reason)."
            .to_string();
        Ok(prompt_result("Site24x7 Active Alarms", text))
    }

    #[prompt(
        name = "outages",
        description = "List recent Site24x7 outages across affected monitors or for a specific monitor"
    )]
    pub async fn prompt_outages(
        &self,
        Parameters(args): Parameters<OutagesPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("7d");
        let mon_part = args
            .monitor_id
            .as_deref()
            .map(|m| format!(", `monitor_id=\"{m}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call `get_outages_report` with `period=\"{period}\"`, `desc=true`{mon_part}.\n\
             Display a Markdown table with Outage ID, Monitor, Start Time, End Time, Duration, Status, and Reason."
        );
        Ok(prompt_result("Site24x7 Outages Report", text))
    }

    #[prompt(
        name = "timeline",
        description = "Fetch monitor detail, events, outages, and poll logs in one unified incident timeline call"
    )]
    pub async fn prompt_timeline(
        &self,
        Parameters(args): Parameters<MonitorIdPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let target = &args.id_or_name;
        let text = format!(
            "Call `get_monitor_timeline` with `monitor_id=\"{target}\"`, `period=\"24h\"`, `logs_limit=10` in **1 single tool call**.\n\n\
             Present:\n\
             - Current monitor status & target summary\n\
             - Chronological incident timeline merging `events` & `outages`\n\
             - Latest 10 per-location `poll_logs`\n\
             - Any partial `warnings` returned by the timeline collector (if present)\n\
             - Concise root-cause summary."
        );
        Ok(prompt_result("Site24x7 Incident Timeline", text))
    }

    // -----------------------------------------------------------------------
    // Reports (5)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "availability",
        description = "Availability summary report (uptime %, downtime, outages, MTTR/MTBF) for a monitor or group"
    )]
    pub async fn prompt_availability(
        &self,
        Parameters(args): Parameters<AvailabilityPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("7d");
        let target_instruction = match resolve_prompt_target_kind(
            &args.target_id,
            args.target_type.as_deref(),
        ) {
            Some(true) => format!(
                "Call `get_availability_report` with `group_id=\"{}\"`, `period=\"{period}\"`, `sort_by=\"availability\"`, `desc=false`.",
                args.target_id
            ),
            Some(false) => format!(
                "Call `get_availability_report` with `monitor_id=\"{}\"`, `period=\"{period}\"`, `sort_by=\"availability\"`, `desc=false`.",
                args.target_id
            ),
            None => format!(
                "Check `list_monitor_groups` first to see whether `{}` matches a group ID or display name (Site24x7 group IDs can be numeric, e.g. 17 digits). If it matches a group, call `get_availability_report` with `group_id=\"{}\"`; otherwise call it with `monitor_id=\"{}\"`. Always pass `period=\"{period}\"`, `sort_by=\"availability\"`, `desc=false`.",
                args.target_id, args.target_id, args.target_id
            ),
        };
        let text = format!(
            "{target_instruction}\n\
             Render a Markdown table showing Monitor, Type, Period, Availability %, Downtime, Outages, MTTR, and MTBF."
        );
        Ok(prompt_result("Site24x7 Availability Report", text))
    }

    #[prompt(
        name = "sla",
        description = "SLA compliance audit for a monitor group highlighting monitors below 99.9% uptime"
    )]
    pub async fn prompt_sla(
        &self,
        Parameters(args): Parameters<SlaPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("30d");
        let text = format!(
            "Call `get_availability_report` with `group_id=\"{}\"`, `period=\"{period}\"`, `sort_by=\"availability\"`, `desc=false`.\n\
             Present a Markdown SLA compliance table and explicitly flag every monitor with `availability_pct < 99.9` as **SLA BREACH** along with its downtime duration and outage count.",
            args.group_id
        );
        Ok(prompt_result("Site24x7 SLA Compliance Audit", text))
    }

    #[prompt(
        name = "performance",
        description = "Performance metrics report (min/avg/max/latest) for a monitor or group"
    )]
    pub async fn prompt_performance(
        &self,
        Parameters(args): Parameters<PerformancePromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("24h");
        let attribute = args.attribute.as_deref().unwrap_or("response_time");
        let target_instruction = match resolve_prompt_target_kind(
            &args.target_id,
            args.target_type.as_deref(),
        ) {
            Some(true) => format!(
                "Call `get_performance_report` with `group_id=\"{}\"`, `attribute=\"{attribute}\"`, `period=\"{period}\"`.",
                args.target_id
            ),
            Some(false) => format!(
                "Call `get_performance_report` with `monitor_id=\"{}\"`, `attribute=\"{attribute}\"`, `period=\"{period}\"`.",
                args.target_id
            ),
            None => format!(
                "Check `list_monitor_groups` first to see whether `{}` matches a group ID or display name (Site24x7 group IDs can be numeric, e.g. 17 digits). If it matches a group, call `get_performance_report` with `group_id=\"{}\"`; otherwise call it with `monitor_id=\"{}\"`. Always pass `attribute=\"{attribute}\"`, `period=\"{period}\"`.",
                args.target_id, args.target_id, args.target_id
            ),
        };
        let text = format!(
            "{target_instruction}\n\
             Render a Markdown table showing Monitor, Attribute, Unit, Period, Min, Avg, Max, Latest, and Sample Count."
        );
        Ok(prompt_result("Site24x7 Performance Report", text))
    }

    #[prompt(
        name = "summary",
        description = "Combined executive availability and latency summary report for a single monitor"
    )]
    pub async fn prompt_summary(
        &self,
        Parameters(args): Parameters<SummaryPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("24h");
        let text = format!(
            "Call `get_summary_report` with `monitor_id=\"{}\"`, `period=\"{period}\"`.\n\
             Display a clean Markdown summary table with Monitor, Type, Period, Availability %, Downtime, Outages, Min RT, Avg RT, and Max RT.",
            args.monitor_id
        );
        Ok(prompt_result("Site24x7 Summary Report", text))
    }

    #[prompt(
        name = "logs",
        description = "Recent per-location poll check logs for a monitor"
    )]
    pub async fn prompt_logs(
        &self,
        Parameters(args): Parameters<LogsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let limit = args.limit.unwrap_or(25);
        let date_clause = match args.date.as_deref() {
            Some(date) => format!(", `date=\"{date}\"`"),
            None => String::new(),
        };
        let text = format!(
            "Call `get_poll_logs` with `monitor_id=\"{}\"`{date_clause}, `limit={limit}` (if `date` is omitted it defaults to today).\n\
             Render a Markdown table showing Timestamp, Location, Status, Response Time (ms), and Detail.",
            args.monitor_id
        );
        Ok(prompt_result("Site24x7 Poll Logs", text))
    }

    // -----------------------------------------------------------------------
    // RCA (3)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "outage-patterns",
        description = "Analyze 30-90 day outage patterns (MTTR, MTBF, clusters, flapping, cascading)"
    )]
    pub async fn prompt_outage_patterns(
        &self,
        Parameters(args): Parameters<OutagePatternsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let days = args.days.unwrap_or(30).clamp(30, 90);
        let deps_clause = match args.dependent_monitor_ids {
            Some(deps) if !deps.is_empty() => format!(", `dependent_monitor_ids={deps:?}`"),
            _ => String::new(),
        };
        let text = format!(
            "Call `analyze_outage_patterns` with `monitor_id=\"{}\"`, `days={days}`{deps_clause} in **1 single tool call**.\n\
             Render:\n\
             - Summary KPIs (`total_outages`, `total_downtime_human`, `mttr_human`, `mtbf_human`, `probable_root_cause`)\n\
             - Recurring clusters, flapping episodes, and cascading correlations table\n\
             - Any `warnings` returned.",
            args.monitor_id
        );
        Ok(prompt_result("Site24x7 Outage Pattern Analysis", text))
    }

    #[prompt(
        name = "alert-audit",
        description = "Audit thresholds, notification profiles, user groups, integrations, and missed alerts"
    )]
    pub async fn prompt_alert_audit(
        &self,
        Parameters(args): Parameters<RcaScopePromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let days = args.days.unwrap_or(30);
        let mon_clause = args
            .monitor_id
            .as_deref()
            .map(|m| format!(", `monitor_id=\"{m}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call `audit_alerting_config` with `days={days}`{mon_clause} in **1 single tool call**.\n\
             Present severity counts (`critical_count`, `high_count`, `medium_count`), configuration gaps, threshold misconfigurations, third-party integration issues, and missed alerts as Markdown tables."
        );
        Ok(prompt_result("Site24x7 Alerting & Threshold Audit", text))
    }

    #[prompt(
        name = "maint-audit",
        description = "Audit maintenance windows, suppressed alerts, and unscheduled recurring outages"
    )]
    pub async fn prompt_maint_audit(
        &self,
        Parameters(args): Parameters<RcaScopePromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let days = args.days.unwrap_or(30);
        let mon_clause = args
            .monitor_id
            .as_deref()
            .map(|m| format!(", `monitor_id=\"{m}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call `audit_maintenance` with `days={days}`{mon_clause} in **1 single tool call**.\n\
             Present active/upcoming/recurring/stale windows, suppressed/broad outage overlaps, and `recommendations` (`ATTACH_TO_EXISTING`, `MODIFY_WINDOW`, `DELETE_STALE`, `CREATE_NEW`)."
        );
        Ok(prompt_result("Site24x7 Maintenance Window Audit", text))
    }

    #[prompt(
        name = "deps",
        description = "Discover upstream/downstream dependent monitors and compute blast radius"
    )]
    pub async fn prompt_deps(
        &self,
        Parameters(args): Parameters<DepsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let source = args.source.as_deref().unwrap_or("auto");
        let text = format!(
            "Call `get_dependency_impact` with `monitor_id=\"{}\"`, `source=\"{source}\"` in **1 single tool call**.\n\
             Present:\n\
             - Root monitor status, `source_used`, `blast_radius_count`, `affected_count`, and `addm_status`\n\
             - Markdown table of dependent monitors (ID, Name, Type, Status, RT, Relation, Source)\n\
             - Any `warnings` returned.",
            args.monitor_id
        );
        Ok(prompt_result(
            "Site24x7 Dependency Impact & Blast Radius",
            text,
        ))
    }

    #[prompt(
        name = "activity",
        description = "Correlate internal Audit Logs, Infra Events, and conditional Azure Activity Logs"
    )]
    pub async fn prompt_activity(
        &self,
        Parameters(args): Parameters<ActivityPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let hours = args.hours.unwrap_or(24).clamp(1, 720);
        let text = format!(
            "Call `analyze_activity_changes` with `monitor_id=\"{}\"`, `hours={hours}` in **1 single tool call**.\n\
             Present:\n\
             - `attribution` verdict (`INTERNAL_OUR_END` / `EXTERNAL_END` / `BOTH_INTERNAL_AND_EXTERNAL` / `NO_CORRELATED_CHANGE`), `confidence`, `azure_check_note`, and `verdict_summary`\n\
             - Chronological Markdown table of `internal_changes`, `external_events`, and `azure_activity_events` highlighting `correlated=true` entries\n\
             - Any `warnings` returned.",
            args.monitor_id
        );
        Ok(prompt_result(
            "Site24x7 Activity & Change Attribution",
            text,
        ))
    }

    #[prompt(
        name = "automation",
        description = "Audit IT Automations, surface KB recommendations, and safely preview dry-run apply plans"
    )]
    pub async fn prompt_automation(
        &self,
        Parameters(args): Parameters<AutomationPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let mode_note = match args.mode.as_deref().map(str::trim) {
            Some("reuse") => {
                let aid = args
                    .automation_id
                    .as_deref()
                    .unwrap_or("<chosen-action-id>");
                format!(
                    "Then preview mapping via the read-only `preview_it_automation` tool with `mode=\"reuse\"`, `automation_id=\"{aid}\"`, `destination_monitor_ids=[\"{}\"]` (NEVER call `apply_it_automation` with `confirm=true` without explicit user approval).",
                    args.monitor_id
                )
            }
            Some("create") => format!(
                "Then preview creating the top KB recommendation via the read-only `preview_it_automation` tool with `mode=\"create\"`, `destination_monitor_ids=[\"{}\"]` (NEVER call `apply_it_automation` with `confirm=true` without explicit user approval).",
                args.monitor_id
            ),
            _ => "If remediation candidates exist, call the read-only `preview_it_automation` tool to show exact planned HTTP requests before asking the user to confirm `apply_it_automation`.".to_string(),
        };
        let text = format!(
            "Call `audit_it_automations` with `monitor_id=\"{}\"`.\n\
             {mode_note}\n\
             Render crisp Markdown tables for:\n\
             1. Available / Mapped Automations (`action_id`, `name`, `action_type`, `mapped_to_target`, `applicability_reason`)\n\
             2. Unmapped Org Automations (`action_id`, `name`, `action_type`)\n\
             3. Missing KB Recommendations (`template_id`, `name`, `action_type`, `trigger_condition`, `rationale`)\n\
             4. Any `warnings` returned.",
            args.monitor_id
        );
        Ok(prompt_result(
            "Site24x7 IT Automation Audit & KB Remediation",
            text,
        ))
    }

    #[prompt(
        name = "rca",
        description = "Execute the full 6-part AIOps Root Cause Analysis orchestrator in 1 tool call"
    )]
    pub async fn prompt_rca(
        &self,
        Parameters(args): Parameters<FullRcaPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let days = args.days.unwrap_or(30).clamp(30, 90);
        let hours = args.activity_hours.unwrap_or(24).clamp(1, 720);
        let text = format!(
            "Call `run_full_rca` with `monitor_id=\"{}\"`, `days={days}`, `activity_hours={hours}` in **1 single tool call**.\n\
             Render an executive AIOps RCA brief covering all 6 subtasks:\n\
             1. **Executive Summary & Prioritized Next Actions** (`executive_summary`, `recommended_next_actions`)\n\
             2. **1. Dependencies & Blast Radius** (`dependency_impact`)\n\
             3. **2. Outage Patterns ({days}d)** (`outage_patterns`: MTTR, MTBF, clusters, flapping, cascading)\n\
             4. **3. Alerting & Threshold Audit** (`alerting_audit`: gaps, misconfigs, missed alerts)\n\
             5. **4. Change & Activity Attribution ({hours}h)** (`activity_attribution`: INTERNAL vs EXTERNAL + Azure note)\n\
             6. **5. Maintenance Window Audit** (`maintenance_audit`)\n\
             7. **6. IT Automation & KB Remediation** (`automation_audit` + safe dry-run hint)\n\
             8. **Warnings** (surface any deduplicated `warnings`).",
            args.monitor_id
        );
        Ok(prompt_result(
            "Site24x7 Full 6-Part AIOps Root Cause Analysis",
            text,
        ))
    }

    // -----------------------------------------------------------------------
    // Phase 1 Intelligence, Security, Rankings, Executive SLA & Org (6)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "problems",
        description = "Inspect Zia AIOps Problems, causal paths, and optional native monitor outage RCA"
    )]
    pub async fn prompt_problems(
        &self,
        Parameters(args): Parameters<ProblemsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("30d");
        let mut extra = Vec::new();
        if let Some(pid) = args.problem_id {
            extra.push(format!("`problem_id=\"{pid}\"`"));
        }
        if let Some(mid) = args.monitor_id {
            extra.push(format!("`monitor_id=\"{mid}\"`"));
        }
        let extra_str = if extra.is_empty() {
            String::new()
        } else {
            format!(", {}", extra.join(", "))
        };
        let text = format!(
            "Call `inspect_problems` with `period=\"{period}\"`{extra_str} in 1 single tool call.\n\
             Summarize total problems, status/RCA status, causal paths (if inspected), and any native `/monitors/rca` diagnostics."
        );
        Ok(prompt_result("Site24x7 AIOps Problems & Native RCA", text))
    }

    #[prompt(
        name = "anomalies",
        description = "Inspect Site24x7 anomaly counts, anomaly report items, and detection thresholds"
    )]
    pub async fn prompt_anomalies(
        &self,
        Parameters(args): Parameters<AnomaliesPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("7d");
        let text = format!(
            "Call `get_anomaly_insights` with `period=\"{period}\"` in 1 single tool call.\n\
             Present likely/confirmed/info counts, detected anomalies, and active scoring/alerting settings."
        );
        Ok(prompt_result("Site24x7 Anomaly Insights", text))
    }

    #[prompt(
        name = "security",
        description = "Audit SSL grades, FQDN cert/domain expiry, website defacement, RBL blocklists, and brand reputation"
    )]
    pub async fn prompt_security(
        &self,
        Parameters(args): Parameters<SecurityPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let threshold = args.days_to_expiry.unwrap_or(30);
        let text = format!(
            "Call `get_security_posture` with `days_to_expiry={threshold}` in 1 single tool call.\n\
             Summarize `overall_risk_level`, expiring/weak SSL certs, defaced links, RBL blocklist hits, and brand reputation threats."
        );
        Ok(prompt_result("Site24x7 Security Posture", text))
    }

    #[prompt(
        name = "rankings",
        description = "Show Top-N & Bottom-N fleet rankings or single-monitor monthly trend + busy-hours"
    )]
    pub async fn prompt_rankings(
        &self,
        Parameters(args): Parameters<RankingsPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let text = if let Some(mid) = args.monitor_id {
            let period = args.period.as_deref().unwrap_or("7d");
            format!(
                "Call `get_performance_rankings` with `monitor_id=\"{mid}\"`, `period=\"{period}\"` in 1 tool call.\n\
                 Present monthly trend points and busy-hours peak latency buckets."
            )
        } else {
            let mt = args.monitor_type.as_deref().unwrap_or("URL");
            let period = args.period.as_deref().unwrap_or("24h");
            format!(
                "Call `get_performance_rankings` with `monitor_type=\"{mt}\"`, `period=\"{period}\"`, `limit=10` in 1 tool call.\n\
                 Present side-by-side Top-N fastest/slowest rankings."
            )
        };
        Ok(prompt_result(
            "Site24x7 Performance Rankings & Busy Hours",
            text,
        ))
    }

    #[prompt(
        name = "sla-exec",
        description = "Show SLA policies and group SLA executive summary"
    )]
    pub async fn prompt_sla_exec(
        &self,
        Parameters(args): Parameters<SlaExecPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let period = args.period.as_deref().unwrap_or("7d");
        let grp = args
            .group_id
            .map(|g| format!(", `group_id=\"{g}\"`"))
            .unwrap_or_default();
        let text = format!(
            "Call `get_sla_executive_report` with `period=\"{period}\"`{grp} in 1 tool call.\n\
             Present configured SLA settings and monitor-level SLA executive summary rows."
        );
        Ok(prompt_result("Site24x7 SLA Executive Report", text))
    }

    #[prompt(
        name = "org",
        description = "Show organization tags, rules, users, status pages, dashboard views, and IT automation logs"
    )]
    pub async fn prompt_org(
        &self,
        Parameters(args): Parameters<OrgPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let mut tool_args = Vec::new();
        if let Some(d) = args.date {
            tool_args.push(format!("`date=\"{d}\"`"));
        }
        if let Some(m) = args.monitor_id {
            tool_args.push(format!("`monitor_id=\"{m}\"`"));
        }
        let arg_str = if tool_args.is_empty() {
            "no filters (default today's automation logs)".to_string()
        } else {
            tool_args.join(", ")
        };
        let text = format!(
            "Call `get_org_context` with {arg_str} in 1 tool call.\n\
             Present counts and details for tags, rules, users, status pages, dashboard views, automation logs, and monitor notes."
        );
        Ok(prompt_result("Site24x7 Organization Context", text))
    }

    // -----------------------------------------------------------------------
    // 884-Operation API Explorer (1)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "api-explorer",
        description = "Discover and safely execute any of the 884 Site24x7 OpenAPI operations across 20 domains"
    )]
    pub async fn prompt_api_explorer(
        &self,
        Parameters(args): Parameters<ApiExplorerPromptArgs>,
    ) -> Result<GetPromptResult, ErrorData> {
        let mut filters = Vec::new();
        if let Some(d) = args.domain {
            filters.push(format!("`domain=\"{d}\"`"));
        }
        if let Some(q) = args.query {
            filters.push(format!("`query=\"{q}\"`"));
        }
        let filter_str = if filters.is_empty() {
            "no filters (or pass domain/query as needed)".to_string()
        } else {
            filters.join(", ")
        };
        let text = format!(
            "1. Call `discover_site24x7_apis` with {filter_str} to locate matching operation IDs across the 884-operation catalog.\n\
             2. To inspect required path/query/body parameters, call `discover_site24x7_apis` with `operation_id=<id>`.\n\
             3. For read-only GET operations, call `execute_site24x7_api(operation_id=<id>, ...)`. If an Account Compatibility Alert is returned, explain the required scope, plan, or portal type clearly.\n\
             4. For mutating POST/PUT/DELETE operations, ALWAYS preview with `dry_run=true` first and NEVER pass `dry_run=false, confirm=true` without explicit user approval."
        );
        Ok(prompt_result("Site24x7 884-Operation API Explorer", text))
    }

    // -----------------------------------------------------------------------
    // Help (1)
    // -----------------------------------------------------------------------

    #[prompt(
        name = "help",
        description = "Print the complete 33-command Site24x7 slash command cheat sheet"
    )]
    pub async fn prompt_help(&self) -> Result<GetPromptResult, ErrorData> {
        let text = "Output the following 33-command Site24x7 zero-UI cheat sheet verbatim (optionally also call `list_monitor_groups` if the user wants live group IDs):\n\n\
            ### Dashboards\n\
            - `/s247-overview [group]` — Executive KPI summary + failing & slowest monitors\n\
            - `/s247-triage` — One-command NOC triage (overview + unhealthy monitors + latest 5 events)\n\
            - `/s247-noc [group]` — Unhealthy/impacted monitors sorted by urgency\n\
            - `/s247-groups [sort]` — Dashboard health rollup by monitor group\n\
            - `/s247-types [sort]` — Dashboard health rollup by monitor type\n\n\
            ### Monitors\n\
            - `/s247-monitors [filters]` — Monitors inventory with status/type/group/search/sort filters\n\
            - `/s247-down` — Down, Critical, and Trouble monitors sorted by response time desc\n\
            - `/s247-slow [limit]` — Top slowest monitors by response time desc\n\
            - `/s247-monitor <id-or-name>` — Live status, locations, and configuration for one monitor\n\n\
            ### Events\n\
            - `/s247-events [page] [limit] [severity]` — Paginated events feed (`page=1, limit=25`)\n\
            - `/s247-alarms` — Currently active Down/Critical/Trouble alarms\n\
            - `/s247-outages [monitor] [period]` — Outage history table (default `7d`)\n\
            - `/s247-timeline <id-or-name>` — Unified incident timeline (detail + events + outages + logs)\n\n\
            ### Reports\n\
            - `/s247-availability [group|monitor] <target-id> [period]` — Availability summary (auto-detects groups/monitors)\n\
            - `/s247-sla <group-id> [period]` — SLA compliance audit flagging monitors < 99.9%\n\
            - `/s247-sla-exec [group-id] [period]` — Executive SLA policies & group SLA summary\n\
            - `/s247-performance [group|monitor] <target-id> [period] [attr]` — Performance report (auto-detects groups/monitors)\n\
            - `/s247-rankings [monitor-id|monitor-type] [period]` — Top-N/Bottom-N fleet rankings or monitor trend + busy-hours\n\
            - `/s247-summary <monitor-id> [period]` — Combined availability + latency summary\n\
            - `/s247-logs <monitor-id> [YYYY-MM-DD] [limit]` — Per-location poll check logs\n\n\
            ### AIOps RCA, Security, Org & 884-Op Explorer\n\
            - `/s247-problems [period] [problem-id] [monitor-id]` — Zia AIOps Problems, causal paths & native `/monitors/rca`\n\
            - `/s247-anomalies [period]` — Anomaly counts, detected anomalies & settings\n\
            - `/s247-security [days]` — SSL/FQDN expiry & grades, defacement, RBL & brand reputation posture\n\
            - `/s247-org [YYYY-MM-DD] [monitor-id]` — Tags, rules, users, status pages, dashboard views & automation logs\n\
            - `/s247-rca <monitor-id> [days] [hours]` — Full 6-part AIOps Root Cause Analysis orchestrator in 1 call\n\
            - `/s247-deps <monitor-id> [auto|cloud|k8s|server|apm|network]` — Dependency discovery & live blast radius\n\
            - `/s247-outage-patterns <monitor-id> [days] [dep1,dep2]` — 30-90d outage pattern & cascading failure analyzer\n\
            - `/s247-alert-audit [monitor-id] [days]` — Threshold, notification, integration, and missed-alert audit\n\
            - `/s247-activity <monitor-id> [hours]` — Internal Audit vs External Infra/Azure change attribution\n\
            - `/s247-maint-audit [monitor-id] [days]` — Maintenance window, suppression, and recurrence audit\n\
            - `/s247-automation <monitor-id> [audit|reuse|create] [automation-id]` — IT Automation audit, KB recs & safe dry-run remediation\n\
            - `/s247-api-explorer [domain] [query]` — Discover & safely run any of the 884 Site24x7 OpenAPI operations\n\n\
            ### Help\n\
            - `/s247-help` — Show this command reference"
            .to_string();
        Ok(prompt_result("Site24x7 Zero-UI Command Reference", text))
    }
}

fn resolve_prompt_target_kind(target_id: &str, target_type: Option<&str>) -> Option<bool> {
    match target_type
        .map(|t| t.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("group") => Some(true),
        Some("monitor") => Some(false),
        _ => {
            let trimmed = target_id.trim();
            if trimmed.starts_with("grp_") {
                Some(true)
            } else if trimmed.starts_with("mon-") {
                Some(false)
            } else {
                None
            }
        }
    }
}

fn prompt_result(description: &str, text: String) -> GetPromptResult {
    GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)])
        .with_description(description)
}
