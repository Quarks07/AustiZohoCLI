use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::config::DataCenter;

/// Global output format options for `s247` commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum OutputFormat {
    #[default]
    Table,
    Json,
    Csv,
}

/// Dual-mode Site24x7 CLI and stdio MCP server (`s247`).
#[derive(Debug, Parser)]
#[command(
    name = "s247",
    version,
    about = "Dual-mode Site24x7 CLI and local stdio MCP server",
    long_about = "Dual-mode Site24x7 terminal CLI and local stdio MCP server for dashboards, monitors, events, reports, and AIOps RCA."
)]
pub struct Cli {
    /// Output format.
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Table)]
    pub format: OutputFormat,

    /// Column name to sort results by.
    #[arg(long, global = true)]
    pub sort: Option<String>,

    /// Sort in descending order.
    #[arg(long, global = true, default_value_t = false)]
    pub desc: bool,

    /// Comma-separated list of columns to include in output.
    #[arg(long, global = true)]
    pub columns: Option<String>,

    /// 1-indexed page number for paginated endpoints.
    #[arg(long, global = true, default_value_t = 1, value_parser = parse_nonzero_usize)]
    pub page: usize,

    /// Maximum number of items per page.
    #[arg(long, global = true, default_value_t = 25, value_parser = parse_nonzero_usize)]
    pub limit: usize,

    /// Zoho / Site24x7 data center region override.
    #[arg(long, global = true, value_enum, env = "S247_DC")]
    pub dc: Option<DataCenter>,

    /// Enable offline mock mode using embedded Site24x7 v2.0 JSON fixtures.
    #[arg(long, global = true, env = "S247_MOCK")]
    pub mock: bool,

    /// Bypass the 45-second in-memory API cache for fresh live data.
    #[arg(long, global = true, default_value_t = false)]
    pub refresh: bool,

    /// Optional Zoho Account/Customer ID (`zaaid` header) for MSP / Business Unit scoping.
    #[arg(long, global = true, env = "S247_ZAAID")]
    pub zaaid: Option<String>,

    /// Force pretty-printed JSON output even when stdout is piped.
    #[arg(long, global = true, default_value_t = false)]
    pub pretty: bool,

    /// Enable verbose debug logging on stderr.
    #[arg(short = 'v', long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

impl Cli {
    /// Parses the global `--columns` comma-separated flag into trimmed non-empty column names.
    pub fn parsed_columns(&self) -> Option<Vec<String>> {
        self.columns.as_deref().and_then(|raw| {
            let cols: Vec<String> = raw
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            if cols.is_empty() { None } else { Some(cols) }
        })
    }
}

/// Top-level `s247` subcommands.
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Manage Zoho OAuth 2.0 authentication and token storage.
    Auth(AuthArgs),

    /// Inspect Site24x7 monitors and monitor groups.
    Monitors(MonitorsArgs),

    /// View operational health dashboards and NOC summaries.
    Dashboard(DashboardArgs),

    /// Query timeline events, active alarms, and outages.
    Events(EventsArgs),

    /// Fetch availability, performance, summary, outage, and poll log reports.
    Reports(ReportsArgs),

    /// Run AIOps Root Cause Analysis (RCA) analyzers (outages, alerting, maintenance).
    Rca(RcaArgs),

    /// Query Zia AIOps Problems and correlated causal paths.
    Problems(ProblemsArgs),

    /// Inspect Site24x7 anomaly detection settings, counts, and anomaly reports.
    Anomalies(AnomaliesArgs),

    /// Inspect SSL/TLS, FQDN expiry, website defacement, RBL blocklist, and brand reputation posture.
    Security(SecurityArgs),

    /// Query organization tags, configuration rules, users, status pages, and IT automation logs.
    Org(OrgArgs),

    /// Discover, inspect, and safely execute any of the 884 embedded Site24x7 OpenAPI operations.
    Ops(OpsArgs),

    /// Server monitoring inventory and catalog operations.
    Servers(DomainOpsArgs),

    /// Cloud monitoring (AWS, Azure, GCP, Kubernetes) inventory and catalog operations.
    Cloud(DomainOpsArgs),

    /// Network devices and topology inventory and catalog operations.
    Network(DomainOpsArgs),

    /// Network Configuration Management (NCM) devices and catalog operations.
    Ncm(DomainOpsArgs),

    /// NetFlow devices, interfaces, and traffic catalog operations.
    Netflow(DomainOpsArgs),

    /// IP Address Management (IPAM) subnets and catalog operations.
    Ipam(DomainOpsArgs),

    /// Real User Monitoring (RUM / Web Transaction) catalog operations.
    Rum(DomainOpsArgs),

    /// APM Insight application monitoring catalog operations.
    Apm(DomainOpsArgs),

    /// AppLogs log profiles and search catalog operations.
    Applogs(DomainOpsArgs),

    /// On-Premise Pollers inventory and catalog operations.
    Pollers(DomainOpsArgs),

    /// Ticketing & ITSM integrations catalog operations.
    Tickets(DomainOpsArgs),

    /// Managed Service Provider (MSP) customer operations (requires MSP portal + --zaaid).
    Msp(DomainOpsArgs),

    /// Enterprise Business Unit (BU) operations (requires Enterprise BU portal + --zaaid).
    Bu(DomainOpsArgs),

    /// Launch the stdio Model Context Protocol (MCP) server for AI assistants.
    Mcp(McpArgs),

    /// Manage the optional keep-alive Unix domain socket agent for warm HTTP/2 CLI speedups.
    Daemon(DaemonArgs),
}

// ---------------------------------------------------------------------------
// auth
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct AuthArgs {
    #[command(subcommand)]
    pub command: AuthCommands,
}

#[derive(Debug, Subcommand)]
pub enum AuthCommands {
    /// Authenticate with Zoho OAuth 2.0 via local loopback callback.
    Login(LoginArgs),

    /// Display current configuration, token backend, and token expiry status.
    Status(StatusArgs),

    /// Call GET /api/current_status to verify OAuth token, scopes, DC, and monitor count.
    Verify,

    /// Force-refresh the cached access token using the stored refresh token.
    Refresh,

    /// Delete stored OAuth tokens from the keyring and fallback file store.
    Logout,
}

#[derive(Debug, Args, Default)]
pub struct StatusArgs {
    /// Also call GET /api/current_status to verify live OAuth token, scopes, and DC.
    #[arg(long)]
    pub check: bool,
}

#[derive(Debug, Args)]
pub struct LoginArgs {
    /// Zoho OAuth Client ID (persisted to config.toml if provided).
    #[arg(long)]
    pub client_id: Option<String>,

    /// Zoho OAuth Client Secret (persisted to config.toml with 0600 permissions if provided).
    #[arg(long)]
    pub client_secret: Option<String>,

    /// Print the authorization URL to stderr without automatically opening a browser.
    #[arg(long)]
    pub no_browser: bool,

    /// Request additional write/admin Zoho OAuth scopes for IT Automation creation and monitor mapping.
    #[arg(long)]
    pub write: bool,
}

// ---------------------------------------------------------------------------
// monitors
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct MonitorsArgs {
    #[command(subcommand)]
    pub command: MonitorsCommands,
}

#[derive(Debug, Subcommand)]
pub enum MonitorsCommands {
    /// List monitors with optional filtering, sorting, column projection, and pagination.
    List(MonitorsListArgs),

    /// Fetch live status and configuration details for a single monitor by ID or name.
    Get {
        /// Monitor ID or exact monitor name (case-insensitive).
        id_or_name: String,
    },

    /// List all monitor groups with live health counts.
    Groups,

    /// Suspend a monitor by ID or name (dry-run preview unless --confirm is passed).
    Suspend {
        /// Monitor ID or exact monitor name (case-insensitive).
        id_or_name: String,

        /// Execute the write operation (without --confirm, prints dry-run preview only).
        #[arg(long, default_value_t = false)]
        confirm: bool,
    },

    /// Activate a suspended monitor by ID or name (dry-run preview unless --confirm is passed).
    Activate {
        /// Monitor ID or exact monitor name (case-insensitive).
        id_or_name: String,

        /// Execute the write operation (without --confirm, prints dry-run preview only).
        #[arg(long, default_value_t = false)]
        confirm: bool,
    },

    /// Trigger an immediate poll for a monitor by ID or name (dry-run preview unless --confirm is passed).
    PollNow {
        /// Monitor ID or exact monitor name (case-insensitive).
        id_or_name: String,

        /// Execute the poll-now operation (without --confirm, prints dry-run preview only).
        #[arg(long, default_value_t = false)]
        confirm: bool,
    },
}

#[derive(Debug, Args, Default)]
pub struct MonitorsListArgs {
    /// Comma-separated status filter (e.g. down,trouble,critical).
    #[arg(long)]
    pub status: Option<String>,

    /// Filter by monitor type (e.g. URL, RESTAPI, SERVER, SSL_CERT, DNS, PORT).
    #[arg(long = "type")]
    pub monitor_type: Option<String>,

    /// Filter by monitor group ID or name.
    #[arg(long)]
    pub group: Option<String>,

    /// Substring search across monitor name, ID, target, or outage reason.
    #[arg(long)]
    pub search: Option<String>,

    /// Show only monitors with active operational issues.
    #[arg(long)]
    pub only_issues: bool,

    /// Fetch only monitor configuration via `/monitors` (skip live `/current_status` merge).
    #[arg(long, default_value_t = false)]
    pub config_only: bool,
}

// ---------------------------------------------------------------------------
// dashboard
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct DashboardArgs {
    #[command(subcommand)]
    pub command: DashboardCommands,
}

#[derive(Debug, Subcommand)]
pub enum DashboardCommands {
    /// Show KPI health overview, failing monitors, and slowest monitors.
    Overview(DashboardScopeArgs),

    /// Render a dense terminal NOC status table sorted by urgency.
    Noc(DashboardScopeArgs),

    /// Aggregate monitor health rolled up by monitor group.
    ByGroup,

    /// Aggregate monitor health rolled up by monitor type.
    ByType,
}

#[derive(Debug, Args, Default)]
pub struct DashboardScopeArgs {
    /// Restrict failing/slowest monitor views to active operational issues.
    #[arg(long)]
    pub only_issues: bool,

    /// Filter dashboard scope to a specific monitor group ID or name.
    #[arg(long)]
    pub group: Option<String>,
}

// ---------------------------------------------------------------------------
// events
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct EventsArgs {
    #[command(subcommand)]
    pub command: EventsCommands,
}

#[derive(Debug, Subcommand)]
pub enum EventsCommands {
    /// List combined active alarms and outage events with filtering and pagination.
    List(EventsListArgs),

    /// List currently active Down, Critical, and Trouble alarms.
    Alarms,

    /// List recent outages across affected monitors or for a specific monitor.
    Outages(EventsOutagesArgs),
}

#[derive(Debug, Args, Default)]
pub struct EventsListArgs {
    /// Comma-separated severity filter (e.g. down,critical,trouble).
    #[arg(long)]
    pub severity: Option<String>,

    /// Filter events to a specific monitor ID or name substring.
    #[arg(long)]
    pub monitor: Option<String>,

    /// Time window filter (e.g. 1h, 6h, 12h, 24h, today, yesterday, 7d, 30d).
    #[arg(long)]
    pub period: Option<String>,
}

#[derive(Debug, Args)]
pub struct EventsOutagesArgs {
    /// Optional monitor ID or name; when omitted, aggregates across affected monitors.
    #[arg(long)]
    pub monitor: Option<String>,

    /// Report period window (e.g. 1h, 24h, 7d, 30d).
    #[arg(long, default_value = "7d")]
    pub period: String,
}

// ---------------------------------------------------------------------------
// reports
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct ReportsArgs {
    #[command(subcommand)]
    pub command: ReportsCommands,
}

#[derive(Debug, Subcommand)]
pub enum ReportsCommands {
    /// Fetch SLA availability summary report for a monitor or monitor group.
    Availability(AvailabilityReportArgs),

    /// Fetch performance metrics report for a monitor or monitor group.
    Performance(PerformanceReportArgs),

    /// Fetch combined availability and latency summary report for a single monitor.
    Summary(MonitorOnlyReportArgs),

    /// Fetch outage history report for a single monitor.
    Outages(MonitorOnlyOutagesArgs),

    /// Fetch recent poll logs for a single monitor.
    Logs(MonitorLogsArgs),

    /// Fetch Top-N performance ranking by monitor type.
    TopN(RankedReportArgs),

    /// Fetch Bottom-N performance ranking by monitor type.
    BottomN(BottomNReportArgs),

    /// Fetch monthly performance and availability trend for a single monitor.
    Trend(TrendReportArgs),

    /// Fetch busy-hours response time segmentation for a single monitor.
    BusyHours(BusyHoursArgs),

    /// Fetch SLA policies and optional group SLA executive summary.
    Sla(SlaExecArgs),

    /// Fetch live fleet status counts globally and grouped by monitor type.
    FleetCounts,
}

/// Mutually exclusive target selector requiring either `--monitor` or `--group`.
#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
pub struct TargetSelector {
    /// Target monitor ID or name.
    #[arg(long)]
    pub monitor: Option<String>,

    /// Target monitor group ID or name.
    #[arg(long)]
    pub group: Option<String>,
}

impl TargetSelector {
    pub fn into_target(self) -> String {
        self.monitor
            .or(self.group)
            .expect("clap ArgGroup enforces either --monitor or --group")
    }
}

#[derive(Debug, Args)]
pub struct AvailabilityReportArgs {
    #[command(flatten)]
    pub target: TargetSelector,

    /// Report period (1h, 6h, 12h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "7d")]
    pub period: String,

    /// SLA availability target percentage (default 99.9).
    #[arg(long)]
    pub sla_target: Option<f64>,
}

#[derive(Debug, Args)]
pub struct PerformanceReportArgs {
    #[command(flatten)]
    pub target: TargetSelector,

    /// Performance metric attribute name.
    #[arg(long, default_value = "response_time")]
    pub attribute: String,

    /// Report period (1h, 6h, 12h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "24h")]
    pub period: String,
}

#[derive(Debug, Args)]
pub struct MonitorOnlyReportArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Report period (1h, 6h, 12h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "24h")]
    pub period: String,
}

#[derive(Debug, Args)]
pub struct MonitorOnlyOutagesArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Report period (1h, 6h, 12h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "30d")]
    pub period: String,
}

#[derive(Debug, Args)]
pub struct MonitorLogsArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Date in YYYY-MM-DD format (defaults to today's local date).
    #[arg(long)]
    pub date: Option<String>,
}

// ---------------------------------------------------------------------------
// rca
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct RcaArgs {
    #[command(subcommand)]
    pub command: RcaCommands,
}

#[derive(Debug, Subcommand)]
pub enum RcaCommands {
    /// Discover upstream/downstream monitor dependencies and compute blast radius.
    Deps(RcaDepsArgs),

    /// Analyze 30-90 day outage patterns (MTTR, MTBF, clusters, flapping, cascading).
    Outages(RcaOutagesArgs),

    /// Audit threshold profiles, notification profiles, user groups, integrations, and missed alerts.
    Alerting(RcaScopeArgs),

    /// Correlate audit logs, infra events, and Azure activity logs for change attribution.
    Activity(RcaActivityArgs),

    /// Audit active/upcoming/recurring/stale maintenance windows and suppressed outages.
    Maintenance(RcaScopeArgs),

    /// Audit or apply Site24x7 IT Automation remediation actions.
    Automation(RcaAutomationArgs),

    /// Fetch native Site24x7 per-outage RCA report (/monitors/rca/{id}).
    Native(RcaNativeArgs),

    /// Run the full 6-part AIOps Root Cause Analysis orchestrator in parallel.
    Full(RcaFullArgs),
}

#[derive(Debug, Args)]
pub struct RcaAutomationArgs {
    #[command(subcommand)]
    pub command: RcaAutomationCommands,
}

#[derive(Debug, Subcommand)]
pub enum RcaAutomationCommands {
    /// Audit existing, unmapped, and KB-recommended IT Automations for a monitor.
    Audit(RcaAutomationAuditArgs),

    /// Fetch IT Automation execution log report (/it_automation/log_report).
    Logs(RcaAutomationLogsArgs),

    /// Create or reuse an IT Automation and map it to destination monitors (dry-run unless --confirm).
    Apply(RcaAutomationApplyArgs),

    /// Unmap an IT Automation from referencing monitors and delete it (dry-run unless --confirm).
    Delete(RcaAutomationDeleteArgs),
}

#[derive(Debug, Args)]
pub struct RcaAutomationDeleteArgs {
    /// IT Automation action_id to unmap and delete.
    #[arg(long = "id", required = true)]
    pub id: String,

    /// Optional comma-separated monitor IDs/names to unmap from before deleting (auto-discovers if omitted).
    #[arg(long)]
    pub monitors: Option<String>,

    /// Execute live/mock write HTTP calls; omitted = safe dry-run preview only.
    #[arg(long, default_value_t = false)]
    pub confirm: bool,
}

#[derive(Debug, Args)]
pub struct RcaAutomationAuditArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,
}

#[derive(Debug, Args)]
pub struct RcaAutomationApplyArgs {
    /// Remediation mode: 'reuse' or 'create'.
    #[arg(long, required = true)]
    pub mode: String,

    /// Comma-separated destination monitor IDs or names.
    #[arg(long, required = true)]
    pub monitors: String,

    /// Existing IT Automation action_id (required for --mode reuse).
    #[arg(long)]
    pub automation_id: Option<String>,

    /// Name for the new IT Automation (required for --mode create).
    #[arg(long)]
    pub name: Option<String>,

    /// Action type for the new IT Automation (required for --mode create).
    #[arg(long)]
    pub action_type: Option<String>,

    /// Optional JSON configuration object for --mode create.
    #[arg(long)]
    pub config: Option<String>,

    /// Execute live/mock write HTTP calls; omitted = safe dry-run preview only.
    #[arg(long, default_value_t = false)]
    pub confirm: bool,
}

#[derive(Debug, Args)]
pub struct RcaFullArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Outage/alert/maintenance lookback window in days (clamped to 30..=90, default 30).
    #[arg(long, default_value_t = 30, value_parser = parse_nonzero_u32)]
    pub days: u32,

    /// Activity log lookback window in hours (1..=720, default 24).
    #[arg(long, default_value_t = 24, value_parser = parse_nonzero_u32)]
    pub hours: u32,
}

#[derive(Debug, Args)]
pub struct RcaDepsArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Dependency source router: auto, cloud, k8s, server, apm, or network.
    #[arg(long, default_value = "auto")]
    pub source: String,
}

#[derive(Debug, Args)]
pub struct RcaActivityArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Lookback window in hours (1..=720, default 24).
    #[arg(long, default_value_t = 24, value_parser = parse_nonzero_u32)]
    pub hours: u32,
}

#[derive(Debug, Args)]
pub struct RcaOutagesArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Optional comma-separated dependent monitor IDs or names for cascading correlation.
    #[arg(long)]
    pub dependents: Option<String>,

    /// Lookback window in days (clamped to 30..=90, default 30).
    #[arg(long, default_value_t = 30, value_parser = parse_nonzero_u32)]
    pub days: u32,

    /// Disable automatic dependency discovery when `--dependents` is omitted.
    #[arg(long, default_value_t = false)]
    pub no_dependents: bool,
}

#[derive(Debug, Args, Default)]
pub struct RcaScopeArgs {
    /// Optional monitor ID or name (defaults to account-wide audit when omitted).
    #[arg(long)]
    pub monitor: Option<String>,

    /// Lookback window in days (default 30).
    #[arg(long, default_value_t = 30, value_parser = parse_nonzero_u32)]
    pub days: u32,
}

#[derive(Debug, Args)]
pub struct RcaNativeArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Outage start timestamp (auto-discovers latest outage when omitted).
    #[arg(long)]
    pub downtime: Option<String>,

    /// Request raw diagnostic HTML/dig payload (`is_raw_data=true`).
    #[arg(long, default_value_t = false)]
    pub raw: bool,
}

#[derive(Debug, Args, Default)]
pub struct RcaAutomationLogsArgs {
    /// Date in YYYY-MM-DD format (defaults to today's local date).
    #[arg(long)]
    pub date: Option<String>,

    /// Optional monitor ID or name filter.
    #[arg(long)]
    pub monitor: Option<String>,
}

#[derive(Debug, Args)]
pub struct RankedReportArgs {
    /// Site24x7 monitor type constant (e.g. URL, RESTAPI, SERVER, SSL_CERT).
    #[arg(long = "type", default_value = "URL")]
    pub monitor_type: String,

    /// Report period (1h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "24h")]
    pub period: String,

    /// Maximum rows to return (default 10).
    #[arg(long, default_value_t = 10, value_parser = parse_nonzero_usize)]
    pub limit: usize,
}

#[derive(Debug, Args)]
pub struct BottomNReportArgs {
    /// Site24x7 monitor type constant (e.g. URL, RESTAPI, SERVER).
    #[arg(long = "type", default_value = "URL")]
    pub monitor_type: String,

    /// Report period (1h, 24h, today, yesterday, 7d, 30d).
    #[arg(long, default_value = "24h")]
    pub period: String,

    /// Maximum rows to return (default 10).
    #[arg(long, default_value_t = 10, value_parser = parse_nonzero_usize)]
    pub limit: usize,

    /// Optional monitor group ID or name filter.
    #[arg(long)]
    pub group: Option<String>,
}

#[derive(Debug, Args)]
pub struct TrendReportArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,
}

#[derive(Debug, Args)]
pub struct BusyHoursArgs {
    /// Target monitor ID or name.
    #[arg(long, required = true)]
    pub monitor: String,

    /// Report period (default 7d).
    #[arg(long, default_value = "7d")]
    pub period: String,

    /// Segmentation type (1 = Hour of Day, 2 = Day of Week, 3 = Day of Month; 0 is rejected).
    #[arg(long, default_value_t = 1)]
    pub segment_type: u32,
}

#[derive(Debug, Args, Default)]
pub struct SlaExecArgs {
    /// Optional monitor group ID or name (auto-selects first group if omitted when available).
    #[arg(long)]
    pub group: Option<String>,

    /// Report period (default 7d).
    #[arg(long, default_value = "7d")]
    pub period: String,
}

// ---------------------------------------------------------------------------
// problems / anomalies / security / org / mcp
// ---------------------------------------------------------------------------

#[derive(Debug, Args)]
pub struct ProblemsArgs {
    #[command(subcommand)]
    pub command: ProblemsCommands,
}

#[derive(Debug, Subcommand)]
pub enum ProblemsCommands {
    /// List AIOps detected Problems across the account.
    List(ProblemsListArgs),

    /// Fetch problem details and correlated causal paths by problem ID.
    Get(ProblemsGetArgs),
}

#[derive(Debug, Args)]
pub struct ProblemsListArgs {
    /// Period code or label (e.g. 5, 30d, 7d, 24h; default 30d).
    #[arg(long, default_value = "30d")]
    pub period: String,
}

#[derive(Debug, Args)]
pub struct ProblemsGetArgs {
    /// Problem ID to inspect.
    pub id: String,
}

#[derive(Debug, Args)]
pub struct AnomaliesArgs {
    #[command(subcommand)]
    pub command: AnomaliesCommands,
}

#[derive(Debug, Subcommand)]
pub enum AnomaliesCommands {
    /// List anomaly events/summaries for a period.
    List(PeriodOptionalArgs),

    /// Show likely, confirmed, and informational anomaly counts.
    Count(PeriodOptionalArgs),

    /// List configured anomaly detection scoring and alerting thresholds.
    Settings,
}

#[derive(Debug, Args)]
pub struct PeriodOptionalArgs {
    /// Report period (default 7d).
    #[arg(long, default_value = "7d")]
    pub period: String,
}

#[derive(Debug, Args)]
pub struct SecurityArgs {
    #[command(subcommand)]
    pub command: SecurityCommands,
}

#[derive(Debug, Subcommand)]
pub enum SecurityCommands {
    /// Parallel security posture rollup across SSL, FQDN, defacement, RBL, and brand reputation.
    Posture(SecuritySslArgs),

    /// Check SSL certificate grades, vulnerabilities, and FQDN domain/cert expiry.
    Ssl(SecuritySslArgs),

    /// Check website defacement monitor status and defaced link counts.
    Defacement,

    /// Check Real-time Blocklist (RBL) IP and domain findings.
    Rbl,

    /// Check Google Safe Browsing / brand reputation URL findings.
    Brand,
}

#[derive(Debug, Args, Default)]
pub struct SecuritySslArgs {
    /// Optional expiry filter threshold in days (default alert window: 30).
    #[arg(long)]
    pub days_to_expiry: Option<u32>,
}

#[derive(Debug, Args)]
pub struct OrgArgs {
    #[command(subcommand)]
    pub command: OrgCommands,
}

#[derive(Debug, Subcommand)]
pub enum OrgCommands {
    /// List organization tags.
    Tags,

    /// List configuration rules.
    Rules,

    /// List Site24x7 users and account contacts.
    Users,

    /// List status pages and custom dashboard views.
    Dashboards,

    /// Parallel organization context summary (tags, rules, users, dashboards, automation logs).
    Context(OrgContextArgs),
}

#[derive(Debug, Args, Default)]
pub struct OrgContextArgs {
    /// Date in YYYY-MM-DD for IT Automation log lookup (defaults to today).
    #[arg(long)]
    pub date: Option<String>,

    /// Optional monitor ID or name to include notes and automation logs filter.
    #[arg(long)]
    pub monitor: Option<String>,
}

#[derive(Debug, Args)]
pub struct OpsArgs {
    #[command(subcommand)]
    pub command: OpsCommands,
}

#[derive(Debug, Subcommand)]
pub enum OpsCommands {
    /// List all 20 Site24x7 OpenAPI domains and operation counts.
    Domains,

    /// List operations in the 884-operation catalog with optional domain/method filters.
    List(OpsListArgs),

    /// Search operations by keyword across id, path, summary, and domain.
    Search(OpsSearchArgs),

    /// Show full parameters, path template, OAuth scopes, and account requirements for an operation.
    Describe(OpsDescribeArgs),

    /// Execute any catalog operation by ID (writes default to dry-run preview unless --confirm).
    Run(OpsRunArgs),
}

#[derive(Debug, Args, Default)]
pub struct OpsListArgs {
    /// Filter by domain slug (e.g. network, msp, bu, core, reports, security).
    #[arg(long)]
    pub domain: Option<String>,

    /// Filter by HTTP method (GET, POST, PUT, DELETE).
    #[arg(long)]
    pub method: Option<String>,

    /// Show only mutating (POST/PUT/DELETE) operations.
    #[arg(long, default_value_t = false)]
    pub writes_only: bool,

    /// Show only read-only (GET) operations.
    #[arg(long, default_value_t = false)]
    pub reads_only: bool,
}

#[derive(Debug, Args)]
pub struct OpsSearchArgs {
    /// Search query (matched against operation id, path, summary, and domain).
    pub query: String,

    /// Optional domain filter.
    #[arg(long)]
    pub domain: Option<String>,
}

#[derive(Debug, Args)]
pub struct OpsDescribeArgs {
    /// Operation ID slug (e.g. network.device_list.list, monitors.suspend).
    pub operation_id: String,
}

#[derive(Debug, Args, Default)]
pub struct OpsRunArgs {
    /// Catalog operation ID slug (or sub-slug when running under a domain shortcut).
    pub operation_id: String,

    /// Path parameter binding in KEY=VALUE form (repeatable).
    #[arg(long = "path", value_name = "KEY=VALUE")]
    pub path_params: Vec<String>,

    /// Query parameter binding in KEY=VALUE form (repeatable).
    #[arg(long = "query", value_name = "KEY=VALUE")]
    pub query_params: Vec<String>,

    /// Optional JSON request body string or `@filepath.json` for POST/PUT operations.
    #[arg(long, value_name = "JSON|@FILE")]
    pub body: Option<String>,

    /// Required to actually execute POST, PUT, or DELETE operations (otherwise dry-run only).
    #[arg(long, default_value_t = false)]
    pub confirm: bool,
}

#[derive(Debug, Args)]
pub struct DomainOpsArgs {
    #[command(subcommand)]
    pub command: DomainOpsCommands,
}

#[derive(Debug, Subcommand)]
pub enum DomainOpsCommands {
    /// Fetch the primary inventory/list endpoint for this domain (auto-detects account compatibility).
    List,

    /// List all embedded catalog operations belonging to this domain.
    ListOps,

    /// Execute any catalog operation in this domain by full or short operation ID.
    Run(OpsRunArgs),
}

#[derive(Debug, Args)]
pub struct McpArgs {
    /// Comma-separated MCP tool modules to expose (default: core,aiops,security,reports,org,ops).
    #[arg(long, default_value = "core,aiops,security,reports,org,ops")]
    pub modules: String,
}

#[derive(Debug, Args)]
pub struct DaemonArgs {
    #[command(subcommand)]
    pub command: DaemonCommands,
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommands {
    /// Start the background Unix socket agent (`$TMPDIR/s247-$UID.sock`).
    Start {
        /// Auto-exit after N seconds of inactivity (default 300s).
        #[arg(long, default_value_t = 300)]
        idle_timeout: u64,

        /// Run the daemon in the foreground instead of detaching (internal / debug).
        #[arg(long, default_value_t = false)]
        foreground: bool,
    },

    /// Stop the running background Unix socket daemon cleanly.
    Stop,

    /// Check whether the local keep-alive daemon socket is running.
    Status,
}

fn parse_nonzero_usize(s: &str) -> Result<usize, String> {
    let val: usize = s
        .trim()
        .parse()
        .map_err(|e| format!("invalid integer '{s}': {e}"))?;
    if val == 0 {
        return Err("value must be >= 1".to_string());
    }
    Ok(val)
}

fn parse_nonzero_u32(s: &str) -> Result<u32, String> {
    let val: u32 = s
        .trim()
        .parse()
        .map_err(|e| format!("invalid integer '{s}': {e}"))?;
    if val == 0 {
        return Err("value must be >= 1".to_string());
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn verify_cli_definition() {
        Cli::command().debug_assert();
    }

    #[test]
    fn global_dc_works_after_auth_login() {
        let cli = Cli::try_parse_from([
            "s247",
            "auth",
            "login",
            "--client-id",
            "1000.ABC",
            "--client-secret",
            "secret",
            "--dc",
            "eu",
            "--no-browser",
        ])
        .expect("parse auth login with global --dc");

        assert_eq!(cli.dc, Some(DataCenter::Eu));
        match cli.command {
            Commands::Auth(auth) => match auth.command {
                AuthCommands::Login(login) => {
                    assert_eq!(login.client_id.as_deref(), Some("1000.ABC"));
                    assert_eq!(login.client_secret.as_deref(), Some("secret"));
                    assert!(login.no_browser);
                }
                _ => panic!("expected Login subcommand"),
            },
            _ => panic!("expected Auth command"),
        }
    }

    #[test]
    fn global_flags_work_before_and_after_subcommands() {
        let after = Cli::try_parse_from([
            "s247",
            "monitors",
            "list",
            "--mock",
            "--format",
            "csv",
            "--sort",
            "response_time",
            "--desc",
            "--columns",
            "name,status,rt",
            "--page",
            "2",
            "--limit",
            "10",
            "--status",
            "down,trouble",
        ])
        .expect("parse global flags after subcommand");

        let before = Cli::try_parse_from([
            "s247",
            "--mock",
            "--format",
            "csv",
            "--sort",
            "response_time",
            "--desc",
            "--columns",
            "name,status,rt",
            "--page",
            "2",
            "--limit",
            "10",
            "monitors",
            "list",
            "--status",
            "down,trouble",
        ])
        .expect("parse global flags before subcommand");

        assert!(after.mock && before.mock);
        assert_eq!(after.format, OutputFormat::Csv);
        assert_eq!(before.format, OutputFormat::Csv);
        assert_eq!(after.sort.as_deref(), Some("response_time"));
        assert_eq!(before.sort.as_deref(), Some("response_time"));
        assert!(after.desc && before.desc);
        assert_eq!(after.page, 2);
        assert_eq!(before.page, 2);
        assert_eq!(after.limit, 10);
        assert_eq!(before.limit, 10);
        assert_eq!(
            after.parsed_columns(),
            Some(vec!["name".into(), "status".into(), "rt".into()])
        );
        assert_eq!(after.parsed_columns(), before.parsed_columns());
    }

    #[test]
    fn reports_target_selector_enforces_mutually_exclusive_required() {
        assert!(Cli::try_parse_from(["s247", "reports", "availability", "--mock"]).is_err());
        assert!(
            Cli::try_parse_from([
                "s247",
                "reports",
                "availability",
                "--monitor",
                "mon-101",
                "--group",
                "grp_prod_web"
            ])
            .is_err()
        );
        let ok = Cli::try_parse_from([
            "s247",
            "reports",
            "availability",
            "--mock",
            "--group",
            "grp_prod_web",
            "--period",
            "7d",
        ])
        .expect("valid group availability args");
        assert!(ok.mock);
    }

    #[test]
    fn dashboard_and_events_subcommands_parse_global_flags() {
        let dash = Cli::try_parse_from([
            "s247",
            "dashboard",
            "by-group",
            "--mock",
            "--sort",
            "down",
            "--desc",
        ])
        .expect("parse dashboard by-group");
        assert!(dash.mock);
        assert_eq!(dash.sort.as_deref(), Some("down"));
        assert!(dash.desc);

        let events = Cli::try_parse_from([
            "s247",
            "events",
            "list",
            "--mock",
            "--severity",
            "down,critical",
            "--period",
            "24h",
            "--page",
            "1",
            "--limit",
            "25",
            "--sort",
            "time",
            "--desc",
        ])
        .expect("parse events list");
        assert!(events.mock);
        assert_eq!(events.page, 1);
        assert_eq!(events.limit, 25);
        assert!(events.desc);
    }

    #[test]
    fn auth_write_and_phase3_rca_subcommands_parse() {
        let login = Cli::try_parse_from(["s247", "auth", "login", "--write", "--dc", "in"])
            .expect("parse auth login --write");
        assert_eq!(login.dc, Some(DataCenter::In));
        match login.command {
            Commands::Auth(a) => match a.command {
                AuthCommands::Login(l) => assert!(l.write),
                _ => panic!("expected login"),
            },
            _ => panic!("expected auth"),
        }

        let apply = Cli::try_parse_from([
            "s247",
            "rca",
            "automation",
            "apply",
            "--mock",
            "--mode",
            "reuse",
            "--monitors",
            "mon-103,mon-104",
            "--automation-id",
            "act-201",
            "--confirm",
        ])
        .expect("parse rca automation apply");
        assert!(apply.mock);
        match apply.command {
            Commands::Rca(r) => match r.command {
                RcaCommands::Automation(auto) => match auto.command {
                    RcaAutomationCommands::Apply(a) => {
                        assert_eq!(a.mode, "reuse");
                        assert!(a.confirm);
                    }
                    _ => panic!("expected apply"),
                },
                _ => panic!("expected automation"),
            },
            _ => panic!("expected rca"),
        }

        let delete_cmd = Cli::try_parse_from([
            "s247",
            "rca",
            "automation",
            "delete",
            "--mock",
            "--id",
            "act-201",
            "--monitors",
            "mon-103",
            "--confirm",
        ])
        .expect("parse rca automation delete");
        assert!(delete_cmd.mock);
        match delete_cmd.command {
            Commands::Rca(r) => match r.command {
                RcaCommands::Automation(auto) => match auto.command {
                    RcaAutomationCommands::Delete(d) => {
                        assert_eq!(d.id, "act-201");
                        assert_eq!(d.monitors.as_deref(), Some("mon-103"));
                        assert!(d.confirm);
                    }
                    _ => panic!("expected delete"),
                },
                _ => panic!("expected automation"),
            },
            _ => panic!("expected rca"),
        }

        let full = Cli::try_parse_from([
            "s247",
            "rca",
            "full",
            "--mock",
            "--monitor",
            "mon-103",
            "--days",
            "60",
            "--hours",
            "48",
        ])
        .expect("parse rca full");
        assert!(full.mock);

        assert!(Cli::try_parse_from(["s247", "monitors", "list", "--limit", "0"]).is_err());
        assert!(Cli::try_parse_from(["s247", "monitors", "list", "--page", "0"]).is_err());
        assert!(
            Cli::try_parse_from([
                "s247",
                "rca",
                "outages",
                "--monitor",
                "mon-103",
                "--days",
                "0"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from(["s247", "rca", "full", "--monitor", "mon-103", "--days", "0"])
                .is_err()
        );
    }
}
