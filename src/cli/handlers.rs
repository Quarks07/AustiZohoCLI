use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::api::{
    AnomalyItemRecord, AnomalySettingRecord, AvailabilityReportRow, AvailabilitySortField,
    BrandReputationItemRecord, ConfigRuleRecord, DashboardGroupSummary, DashboardSortField,
    DashboardViewRecord, DefacementItemRecord, EventFilter, EventRecord, EventSortField,
    ItAutomationLogRecord, MonitorFilter, MonitorGroupRecord, MonitorRecord, MonitorSortField,
    MonitorStatus, OutageRecord, PerformanceReportRow, PollLogRecord, RankedPerformanceItem,
    ReportPeriod, Site24x7Client, Site24x7Service, SortOrder, SslCertSecurityRecord,
    StatusDashboardRecord, SummaryReport, TagRecord, UserRecord,
};
use crate::auth::{AuthManager, AuthStatus};
use crate::config::{AppConfig, DataCenter};
use crate::error::AppError;

use super::args::{
    AnomaliesArgs, AnomaliesCommands, AuthArgs, AuthCommands, Cli, DashboardArgs,
    DashboardCommands, EventsArgs, EventsCommands, LoginArgs, McpArgs, MonitorsArgs,
    MonitorsCommands, OrgArgs, OrgCommands, OutputFormat, ProblemsArgs, ProblemsCommands, RcaArgs,
    RcaAutomationCommands, RcaCommands, ReportsArgs, ReportsCommands, SecurityArgs,
    SecurityCommands, StatusArgs,
};
use super::format::{
    print_activity_attribution_report, print_alerting_audit_report, print_dashboard_overview,
    print_dependency_impact_summary, print_full_rca_report, print_it_automation_apply_result,
    print_it_automation_audit_report, print_maintenance_audit_report, print_monitor_detail,
    print_outage_pattern_analysis, print_paginated, print_rows, resolve_columns, write_json_stdout,
    write_stdout_line,
};
use super::phase1_format::{
    print_anomaly_count, print_anomaly_list, print_brand_reputation_report,
    print_busy_hours_report, print_defacement_report, print_fleet_counts, print_native_monitor_rca,
    print_org_context, print_problem_detail, print_problems_list, print_ranked_report,
    print_rbl_report, print_security_posture, print_sla_composite, print_ssl_report,
    print_trend_report,
};

/// Constructs a `Site24x7Service` wired for either `--mock` offline fixtures or Live OAuth.
pub fn build_service(
    cli: &Cli,
    config: &AppConfig,
    interactive: bool,
) -> Result<Site24x7Service, AppError> {
    if cli.mock {
        Ok(Site24x7Service::with_rca_endpoints(
            Site24x7Client::mock(),
            config.rca_endpoints.clone(),
        ))
    } else {
        let auth = Arc::new(AuthManager::new(config.clone())?);
        let client = Site24x7Client::live(auth, config.dc.api_base_url(), interactive)?
            .with_bypass_disk_cache(cli.refresh);
        Ok(Site24x7Service::with_rca_endpoints(
            client,
            config.rca_endpoints.clone(),
        ))
    }
}

/// Launches the stdio MCP server (strictly non-interactive auth in live mode).
pub async fn handle_mcp(cli: &Cli, config: &AppConfig, mcp_args: &McpArgs) -> Result<(), AppError> {
    let service = build_service(cli, config, false)?;
    let modules = parse_csv_strings(Some(&mcp_args.modules));
    crate::mcp::run_stdio_server(service, &modules).await
}

// ---------------------------------------------------------------------------
// auth handlers
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AuthActionSummary {
    status: &'static str,
    dc: DataCenter,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<DateTime<Utc>>,
    message: String,
}

pub async fn handle_auth(cli: &Cli, auth: &AuthArgs) -> Result<(), AppError> {
    match &auth.command {
        AuthCommands::Login(args) => handle_login(args, cli.dc, cli.format).await,
        AuthCommands::Status(args) => handle_status(cli, args).await,
        AuthCommands::Verify => handle_verify(cli).await,
        AuthCommands::Refresh => handle_refresh(cli.dc, cli.format).await,
        AuthCommands::Logout => handle_logout(cli.dc, cli.format),
    }
}

async fn handle_login(
    args: &LoginArgs,
    dc_override: Option<DataCenter>,
    format: OutputFormat,
) -> Result<(), AppError> {
    if args.client_id.is_some() || args.client_secret.is_some() || dc_override.is_some() {
        let config_path = AppConfig::config_file_path()?;
        let mut file_cfg = AppConfig::load_file_only(&config_path)?;
        if let Some(id) = args
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            file_cfg.client_id = Some(id.to_string());
        }
        if let Some(secret) = args
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            file_cfg.client_secret = Some(secret.to_string());
        }
        if let Some(dc) = dc_override {
            file_cfg.dc = dc;
        }
        let saved_path = file_cfg.save()?;
        tracing::info!(path = %saved_path.display(), "Saved client configuration");
    }

    let mut config = AppConfig::load(dc_override)?;
    if args.write {
        for scope in crate::config::write_scopes() {
            if !config.scopes.iter().any(|s| s == &scope) {
                config.scopes.push(scope);
            }
        }
    }
    config.require_client_credentials()?;
    let configured_dc = config.dc;

    let manager = AuthManager::new(config)?;
    let bundle = manager.login(args.no_browser).await?;

    if dc_override.is_none()
        && bundle.dc != configured_dc
        && let Ok(config_path) = AppConfig::config_file_path()
        && let Ok(mut file_cfg) = AppConfig::load_file_only(&config_path)
    {
        file_cfg.dc = bundle.dc;
        let _ = file_cfg.save();
    }

    match format {
        OutputFormat::Json => {
            let summary = AuthActionSummary {
                status: "authenticated",
                dc: bundle.dc,
                expires_at: Some(bundle.expires_at),
                message: "Successfully authenticated with Zoho OAuth 2.0".to_string(),
            };
            write_json_stdout(&summary)?;
        }
        OutputFormat::Csv => {
            write_stdout_line("status,dc,expires_at")?;
            write_stdout_line(&format!(
                "authenticated,{},{}",
                bundle.dc,
                bundle.expires_at.to_rfc3339()
            ))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!(
                "Successfully authenticated with Site24x7 (DC: {}).",
                bundle.dc
            ))?;
            write_stdout_line(&format!("Granted scopes: {}", bundle.scopes.join(", ")))?;
            write_stdout_line(&format!(
                "Access token expires at: {}",
                bundle.expires_at.to_rfc3339()
            ))?;
        }
    }

    Ok(())
}

#[derive(Serialize)]
struct LiveCheckSummary {
    verified: bool,
    mode: &'static str,
    dc: DataCenter,
    api_base_url: String,
    total_monitors: usize,
    up: usize,
    down: usize,
    trouble: usize,
    critical: usize,
    maintenance: usize,
}

#[derive(Serialize)]
struct StatusWithCheck {
    #[serde(flatten)]
    auth: AuthStatus,
    live_check: LiveCheckSummary,
}

async fn run_live_check(cli: &Cli, config: &AppConfig) -> Result<LiveCheckSummary, AppError> {
    let service = build_service(cli, config, false)?;
    let overview = service.verify_connection().await?;
    Ok(LiveCheckSummary {
        verified: true,
        mode: if cli.mock { "mock" } else { "live" },
        dc: config.dc,
        api_base_url: config.dc.api_base_url().to_string(),
        total_monitors: overview.total_monitors,
        up: overview.up,
        down: overview.down,
        trouble: overview.trouble,
        critical: overview.critical,
        maintenance: overview.maintenance,
    })
}

async fn handle_status(cli: &Cli, args: &StatusArgs) -> Result<(), AppError> {
    let config = AppConfig::load(cli.dc)?;
    let manager = AuthManager::new(config.clone())?;
    let status = manager.status()?;

    if !args.check {
        match cli.format {
            OutputFormat::Json => {
                write_json_stdout(&status)?;
            }
            OutputFormat::Csv => {
                print_status_csv(&status)?;
            }
            OutputFormat::Table => {
                print_status_table(&status)?;
            }
        }
        return Ok(());
    }

    let live_check = run_live_check(cli, &config).await?;
    match cli.format {
        OutputFormat::Json => {
            let combined = StatusWithCheck {
                auth: status,
                live_check,
            };
            write_json_stdout(&combined)?;
        }
        OutputFormat::Csv => {
            print_status_csv(&status)?;
            write_stdout_line("")?;
            print_verify_csv(&live_check)?;
        }
        OutputFormat::Table => {
            print_status_table(&status)?;
            write_stdout_line("")?;
            print_verify_table(&live_check)?;
        }
    }

    Ok(())
}

async fn handle_verify(cli: &Cli) -> Result<(), AppError> {
    let config = AppConfig::load(cli.dc)?;
    let live_check = run_live_check(cli, &config).await?;

    match cli.format {
        OutputFormat::Json => {
            write_json_stdout(&live_check)?;
        }
        OutputFormat::Csv => {
            print_verify_csv(&live_check)?;
        }
        OutputFormat::Table => {
            print_verify_table(&live_check)?;
        }
    }

    Ok(())
}

fn print_verify_table(check: &LiveCheckSummary) -> Result<(), AppError> {
    write_stdout_line("Live Site24x7 API Verification")?;
    write_stdout_line("------------------------------")?;
    write_stdout_line(&format!("{:<22} {}", "Verified:", check.verified))?;
    write_stdout_line(&format!("{:<22} {}", "Mode:", check.mode))?;
    write_stdout_line(&format!("{:<22} {}", "Data Center:", check.dc))?;
    write_stdout_line(&format!("{:<22} {}", "API Base URL:", check.api_base_url))?;
    write_stdout_line(&format!(
        "{:<22} {}",
        "Total Monitors:", check.total_monitors
    ))?;
    write_stdout_line(&format!(
        "{:<22} up={}, down={}, trouble={}, critical={}, maintenance={}",
        "Status Breakdown:", check.up, check.down, check.trouble, check.critical, check.maintenance
    ))
}

fn print_verify_csv(check: &LiveCheckSummary) -> Result<(), AppError> {
    write_stdout_line(
        "verified,mode,dc,api_base_url,total_monitors,up,down,trouble,critical,maintenance",
    )?;
    write_stdout_line(&format!(
        "{},{},{},{},{},{},{},{},{},{}",
        check.verified,
        check.mode,
        check.dc,
        check.api_base_url,
        check.total_monitors,
        check.up,
        check.down,
        check.trouble,
        check.critical,
        check.maintenance,
    ))
}

async fn handle_refresh(
    dc_override: Option<DataCenter>,
    format: OutputFormat,
) -> Result<(), AppError> {
    let config = AppConfig::load(dc_override)?;
    let manager = AuthManager::new(config)?;
    let bundle = manager.force_refresh().await?;

    match format {
        OutputFormat::Json => {
            let summary = AuthActionSummary {
                status: "refreshed",
                dc: bundle.dc,
                expires_at: Some(bundle.expires_at),
                message: "Access token refreshed successfully".to_string(),
            };
            write_json_stdout(&summary)?;
        }
        OutputFormat::Csv => {
            write_stdout_line("status,dc,expires_at")?;
            write_stdout_line(&format!(
                "refreshed,{},{}",
                bundle.dc,
                bundle.expires_at.to_rfc3339()
            ))?;
        }
        OutputFormat::Table => {
            write_stdout_line(&format!("Access token refreshed (DC: {}).", bundle.dc))?;
            write_stdout_line(&format!("New expiry: {}", bundle.expires_at.to_rfc3339()))?;
        }
    }

    Ok(())
}

fn handle_logout(dc_override: Option<DataCenter>, format: OutputFormat) -> Result<(), AppError> {
    let config = AppConfig::load(dc_override)?;
    let dc = config.dc;
    let manager = AuthManager::new(config)?;
    manager.logout()?;

    match format {
        OutputFormat::Json => {
            let summary = AuthActionSummary {
                status: "logged_out",
                dc,
                expires_at: None,
                message: "Stored OAuth tokens deleted".to_string(),
            };
            write_json_stdout(&summary)?;
        }
        OutputFormat::Csv => {
            write_stdout_line("status,message")?;
            write_stdout_line("logged_out,Stored OAuth tokens deleted")?;
        }
        OutputFormat::Table => {
            write_stdout_line("Logged out: stored OAuth tokens have been removed.")?;
        }
    }

    Ok(())
}

fn print_status_table(status: &AuthStatus) -> Result<(), AppError> {
    let client_id_display = status
        .client_id_masked
        .as_deref()
        .unwrap_or("<not configured>");
    let client_secret_display = if status.client_secret_configured {
        "<configured>"
    } else {
        "<not configured>"
    };
    let token_state = if !status.token_stored {
        "none (run `s247 auth login`)".to_string()
    } else {
        let ttl = status.remaining_ttl_seconds.unwrap_or(0);
        if ttl <= 0 {
            format!("stored (expired {}s ago)", ttl.abs())
        } else {
            format!("stored (valid, {}s remaining)", ttl)
        }
    };

    write_stdout_line("s247 Authentication Status")?;
    write_stdout_line("--------------------------")?;
    write_stdout_line(&format!("{:<22} {}", "Config File:", status.config_path))?;
    write_stdout_line(&format!("{:<22} {}", "Data Center:", status.dc))?;
    write_stdout_line(&format!("{:<22} {}", "API Base URL:", status.api_base_url))?;
    write_stdout_line(&format!(
        "{:<22} {}",
        "Accounts URL:", status.accounts_base_url
    ))?;
    write_stdout_line(&format!("{:<22} {}", "Client ID:", client_id_display))?;
    write_stdout_line(&format!(
        "{:<22} {}",
        "Client Secret:", client_secret_display
    ))?;
    write_stdout_line(&format!(
        "{:<22} {}",
        "Token Backend:", status.token_backend
    ))?;
    write_stdout_line(&format!("{:<22} {}", "Token Status:", token_state))?;
    if let Some(token_dc) = status.token_dc {
        write_stdout_line(&format!("{:<22} {}", "Token DC:", token_dc))?;
    }
    if let Some(expires_at) = status.expires_at {
        write_stdout_line(&format!(
            "{:<22} {}",
            "Expires At:",
            expires_at.to_rfc3339()
        ))?;
    }
    write_stdout_line(&format!("{:<22} {}", "Scopes:", status.scopes.join(", ")))
}

fn print_status_csv(status: &AuthStatus) -> Result<(), AppError> {
    write_stdout_line(
        "config_path,dc,api_base_url,client_id_masked,client_secret_configured,token_backend,token_stored,remaining_ttl_seconds,expires_at",
    )?;
    write_stdout_line(&format!(
        "\"{}\",{},{},\"{}\",{},\"{}\",{},{},{}",
        status.config_path.replace('"', "\"\""),
        status.dc,
        status.api_base_url,
        status.client_id_masked.as_deref().unwrap_or(""),
        status.client_secret_configured,
        status.token_backend.replace('"', "\"\""),
        status.token_stored,
        status
            .remaining_ttl_seconds
            .map(|v| v.to_string())
            .unwrap_or_default(),
        status
            .expires_at
            .map(|t| t.to_rfc3339())
            .unwrap_or_default(),
    ))
}

// ---------------------------------------------------------------------------
// monitors handlers
// ---------------------------------------------------------------------------

pub async fn handle_monitors(
    cli: &Cli,
    service: &Site24x7Service,
    monitors: &MonitorsArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();

    match &monitors.command {
        MonitorsCommands::List(args) => {
            resolve_columns::<MonitorRecord>(cols.as_deref())?;
            let statuses = parse_csv_statuses(args.status.as_deref())?;
            let filter = MonitorFilter {
                statuses,
                monitor_type: args.monitor_type.clone(),
                group: args.group.clone(),
                search: args.search.clone(),
                only_issues: args.only_issues,
            };
            let sort_by = match cli.sort.as_deref() {
                Some(col) => MonitorSortField::from_str(col)?,
                None => MonitorSortField::Status,
            };
            let order = SortOrder::from_desc_flag(cli.desc);
            let page = if args.config_only {
                service
                    .list_monitors_config_only(
                        &filter,
                        sort_by,
                        order,
                        cli.page,
                        cli.limit,
                        Some(cli.refresh),
                    )
                    .await?
            } else {
                service
                    .list_monitors(
                        &filter,
                        sort_by,
                        order,
                        cli.page,
                        cli.limit,
                        Some(cli.refresh),
                    )
                    .await?
            };
            print_paginated(&page, cli.format, cols.as_deref())
        }
        MonitorsCommands::Get { id_or_name } => {
            if cols.is_some() && cli.format == OutputFormat::Csv {
                resolve_columns::<MonitorRecord>(cols.as_deref())?;
            }
            let detail = service.get_monitor(id_or_name).await?;
            print_monitor_detail(&detail, cli.format, cols.as_deref())
        }
        MonitorsCommands::Groups => {
            resolve_columns::<MonitorGroupRecord>(cols.as_deref())?;
            let groups = service.list_monitor_groups(Some(cli.refresh)).await?;
            print_rows(&groups, cli.format, cols.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// dashboard handlers
// ---------------------------------------------------------------------------

pub async fn handle_dashboard(
    cli: &Cli,
    service: &Site24x7Service,
    dashboard: &DashboardArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();

    match &dashboard.command {
        DashboardCommands::Overview(scope) => {
            resolve_columns::<MonitorRecord>(cols.as_deref())?;
            let overview = service
                .get_dashboard_overview(
                    scope.only_issues,
                    scope.group.as_deref(),
                    Some(cli.refresh),
                )
                .await?;
            print_dashboard_overview(&overview, cli.format, cols.as_deref())
        }
        DashboardCommands::Noc(scope) => {
            resolve_columns::<MonitorRecord>(cols.as_deref())?;
            let filter = MonitorFilter {
                group: scope.group.clone(),
                only_issues: scope.only_issues,
                ..Default::default()
            };
            let sort_by = match cli.sort.as_deref() {
                Some(col) => MonitorSortField::from_str(col)?,
                None => MonitorSortField::Status,
            };
            let order = SortOrder::from_desc_flag(cli.desc);
            let page = service
                .list_monitors(
                    &filter,
                    sort_by,
                    order,
                    cli.page,
                    cli.limit,
                    Some(cli.refresh),
                )
                .await?;
            print_paginated(&page, cli.format, cols.as_deref())
        }
        DashboardCommands::ByGroup => {
            resolve_columns::<DashboardGroupSummary>(cols.as_deref())?;
            let (sort_by, order) = match cli.sort.as_deref() {
                Some(col) => (
                    DashboardSortField::from_str(col)?,
                    SortOrder::from_desc_flag(cli.desc),
                ),
                None => (DashboardSortField::Down, SortOrder::Desc),
            };
            let rows = service.get_dashboard_by_group(sort_by, order).await?;
            print_rows(&rows, cli.format, cols.as_deref())
        }
        DashboardCommands::ByType => {
            resolve_columns::<DashboardGroupSummary>(cols.as_deref())?;
            let (sort_by, order) = match cli.sort.as_deref() {
                Some(col) => (
                    DashboardSortField::from_str(col)?,
                    SortOrder::from_desc_flag(cli.desc),
                ),
                None => (DashboardSortField::Down, SortOrder::Desc),
            };
            let rows = service.get_dashboard_by_type(sort_by, order).await?;
            print_rows(&rows, cli.format, cols.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// events handlers
// ---------------------------------------------------------------------------

pub async fn handle_events(
    cli: &Cli,
    service: &Site24x7Service,
    events: &EventsArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();

    match &events.command {
        EventsCommands::List(args) => {
            resolve_columns::<EventRecord>(cols.as_deref())?;
            let severities = parse_csv_strings(args.severity.as_deref());
            let period = args
                .period
                .as_deref()
                .map(ReportPeriod::from_str)
                .transpose()?;
            let filter = EventFilter {
                severities,
                monitor: args.monitor.clone(),
                period,
            };
            let (sort_by, order) = match cli.sort.as_deref() {
                Some(col) => (
                    EventSortField::from_str(col)?,
                    SortOrder::from_desc_flag(cli.desc),
                ),
                None => (EventSortField::Time, SortOrder::Desc),
            };
            let page = service
                .list_events(
                    &filter,
                    sort_by,
                    order,
                    cli.page,
                    cli.limit,
                    Some(cli.refresh),
                )
                .await?;
            print_paginated(&page, cli.format, cols.as_deref())
        }
        EventsCommands::Alarms => {
            resolve_columns::<EventRecord>(cols.as_deref())?;
            let alarms = service.list_alarms().await?;
            print_rows(&alarms, cli.format, cols.as_deref())
        }
        EventsCommands::Outages(args) => {
            resolve_columns::<OutageRecord>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let page = service
                .list_outages(
                    args.monitor.as_deref(),
                    Some(period),
                    cli.desc,
                    cli.page,
                    cli.limit,
                )
                .await?;
            print_paginated(&page, cli.format, cols.as_deref())
        }
    }
}

// ---------------------------------------------------------------------------
// reports handlers
// ---------------------------------------------------------------------------

pub async fn handle_reports(
    cli: &Cli,
    service: &Site24x7Service,
    reports: &ReportsArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();

    match &reports.command {
        ReportsCommands::Availability(args) => {
            resolve_columns::<AvailabilityReportRow>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let sort_by = match cli.sort.as_deref() {
                Some(col) => AvailabilitySortField::from_str(col)?,
                None => AvailabilitySortField::Availability,
            };
            let order = SortOrder::from_desc_flag(cli.desc);
            let is_group_hint = Some(args.target.group.is_some());
            let target = args
                .target
                .monitor
                .as_deref()
                .or(args.target.group.as_deref())
                .ok_or_else(|| {
                    AppError::InvalidArgument("Provide --monitor or --group".to_string())
                })?;
            let rows = service
                .get_availability_report_for_target(
                    target,
                    is_group_hint,
                    period,
                    sort_by,
                    order,
                    args.sla_target,
                )
                .await?;
            print_rows(&rows, cli.format, cols.as_deref())
        }
        ReportsCommands::Performance(args) => {
            resolve_columns::<PerformanceReportRow>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let is_group_hint = Some(args.target.group.is_some());
            let target = args
                .target
                .monitor
                .as_deref()
                .or(args.target.group.as_deref())
                .ok_or_else(|| {
                    AppError::InvalidArgument("Provide --monitor or --group".to_string())
                })?;
            let rows = service
                .get_performance_report_for_target(
                    target,
                    is_group_hint,
                    Some(&args.attribute),
                    period,
                )
                .await?;
            print_rows(&rows, cli.format, cols.as_deref())
        }
        ReportsCommands::Summary(args) => {
            resolve_columns::<SummaryReport>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service.get_summary_report(&args.monitor, period).await?;
            print_rows(&[report], cli.format, cols.as_deref())
        }
        ReportsCommands::Outages(args) => {
            resolve_columns::<OutageRecord>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let page = service
                .list_outages(
                    Some(&args.monitor),
                    Some(period),
                    cli.desc,
                    cli.page,
                    cli.limit,
                )
                .await?;
            print_paginated(&page, cli.format, cols.as_deref())
        }
        ReportsCommands::Logs(args) => {
            resolve_columns::<PollLogRecord>(cols.as_deref())?;
            let logs = service
                .get_poll_logs(&args.monitor, args.date.as_deref(), cli.limit)
                .await?;
            print_rows(&logs, cli.format, cols.as_deref())
        }
        ReportsCommands::TopN(args) => {
            resolve_columns::<RankedPerformanceItem>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service
                .get_top_n_report(&args.monitor_type, Some(period), args.limit)
                .await?;
            print_ranked_report(&report, cli.format, cols.as_deref())
        }
        ReportsCommands::BottomN(args) => {
            resolve_columns::<RankedPerformanceItem>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service
                .get_bottom_n_report(
                    &args.monitor_type,
                    Some(period),
                    args.limit,
                    args.group.as_deref(),
                )
                .await?;
            print_ranked_report(&report, cli.format, cols.as_deref())
        }
        ReportsCommands::Trend(args) => {
            let report = service.get_trend_report(&args.monitor).await?;
            print_trend_report(&report, cli.format)
        }
        ReportsCommands::BusyHours(args) => {
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service
                .get_busy_hours_report(&args.monitor, Some(period), Some(args.segment_type))
                .await?;
            print_busy_hours_report(&report, cli.format)
        }
        ReportsCommands::Sla(args) => {
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service
                .get_sla_executive_report(args.group.as_deref(), Some(period))
                .await?;
            print_sla_composite(&report, cli.format)
        }
        ReportsCommands::FleetCounts => {
            let report = service.get_fleet_status_counts().await?;
            print_fleet_counts(&report, cli.format)
        }
    }
}

// ---------------------------------------------------------------------------
// rca handlers
// ---------------------------------------------------------------------------

pub async fn handle_rca(
    cli: &Cli,
    service: &Site24x7Service,
    rca: &RcaArgs,
) -> Result<(), AppError> {
    match &rca.command {
        RcaCommands::Deps(args) => {
            let impact = service
                .get_dependency_impact(&args.monitor, Some(&args.source), Some(cli.refresh))
                .await?;
            print_dependency_impact_summary(&impact, cli.format)
        }
        RcaCommands::Outages(args) => {
            let deps = parse_csv_strings(args.dependents.as_deref());
            let analysis = service
                .analyze_outage_patterns(
                    &args.monitor,
                    &deps,
                    Some(args.days),
                    Some(!args.no_dependents),
                    Some(cli.refresh),
                )
                .await?;
            print_outage_pattern_analysis(&analysis, cli.format)
        }
        RcaCommands::Alerting(args) => {
            let report = service
                .audit_alerting_config(args.monitor.as_deref(), Some(args.days), Some(cli.refresh))
                .await?;
            print_alerting_audit_report(&report, cli.format)
        }
        RcaCommands::Activity(args) => {
            let report = service
                .analyze_activity_changes(&args.monitor, Some(args.hours), Some(cli.refresh))
                .await?;
            print_activity_attribution_report(&report, cli.format)
        }
        RcaCommands::Maintenance(args) => {
            let report = service
                .audit_maintenance(args.monitor.as_deref(), Some(args.days), Some(cli.refresh))
                .await?;
            print_maintenance_audit_report(&report, cli.format)
        }
        RcaCommands::Automation(auto) => match &auto.command {
            RcaAutomationCommands::Audit(args) => {
                let report = service
                    .audit_it_automations(&args.monitor, Some(cli.refresh))
                    .await?;
                print_it_automation_audit_report(&report, cli.format)
            }
            RcaAutomationCommands::Logs(args) => {
                let cols = cli.parsed_columns();
                resolve_columns::<ItAutomationLogRecord>(cols.as_deref())?;
                let logs = service
                    .get_it_automation_logs(args.date.as_deref(), args.monitor.as_deref())
                    .await?;
                print_rows(&logs, cli.format, cols.as_deref())
            }
            RcaAutomationCommands::Apply(args) => {
                let dest_ids = parse_csv_strings(Some(&args.monitors));
                let cfg_val: Option<serde_json::Value> = match args.config.as_deref() {
                    Some(raw) if !raw.trim().is_empty() => Some(serde_json::from_str(raw)?),
                    _ => None,
                };
                // Safe default: dry_run=true unless --confirm is explicitly provided
                let (dry_run, confirm) = if args.confirm {
                    (Some(false), Some(true))
                } else {
                    (Some(true), Some(false))
                };
                let res = service
                    .apply_it_automation(
                        &args.mode,
                        &dest_ids,
                        args.automation_id.as_deref(),
                        args.name.as_deref(),
                        args.action_type.as_deref(),
                        cfg_val.as_ref(),
                        dry_run,
                        confirm,
                    )
                    .await?;
                print_it_automation_apply_result(&res, cli.format)
            }
            RcaAutomationCommands::Delete(args) => {
                let mon_ids = parse_csv_strings(args.monitors.as_deref());
                let (dry_run, confirm) = if args.confirm {
                    (Some(false), Some(true))
                } else {
                    (Some(true), Some(false))
                };
                let res = service
                    .delete_it_automation(&args.id, &mon_ids, dry_run, confirm)
                    .await?;
                print_it_automation_apply_result(&res, cli.format)
            }
        },
        RcaCommands::Native(args) => {
            let report = service
                .get_native_monitor_rca(&args.monitor, args.downtime.as_deref(), args.raw)
                .await?;
            print_native_monitor_rca(&report, cli.format)
        }
        RcaCommands::Full(args) => {
            let report = service
                .run_full_rca(
                    &args.monitor,
                    Some(args.days),
                    Some(args.hours),
                    Some(cli.refresh),
                )
                .await?;
            print_full_rca_report(&report, cli.format)
        }
    }
}

// ---------------------------------------------------------------------------
// problems / anomalies / security / org handlers
// ---------------------------------------------------------------------------

pub async fn handle_problems(
    cli: &Cli,
    service: &Site24x7Service,
    problems: &ProblemsArgs,
) -> Result<(), AppError> {
    match &problems.command {
        ProblemsCommands::List(args) => {
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service.get_problems(Some(period)).await?;
            print_problems_list(&report, cli.format)
        }
        ProblemsCommands::Get(args) => {
            let detail = service.get_problem_detail(&args.id).await?;
            print_problem_detail(&detail, cli.format)
        }
    }
}

pub async fn handle_anomalies(
    cli: &Cli,
    service: &Site24x7Service,
    anomalies: &AnomaliesArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();
    match &anomalies.command {
        AnomaliesCommands::List(args) => {
            resolve_columns::<AnomalyItemRecord>(cols.as_deref())?;
            let period = ReportPeriod::from_str(&args.period)?;
            let report = service.get_anomaly_report(Some(period)).await?;
            print_anomaly_list(&report, cli.format, cols.as_deref())
        }
        AnomaliesCommands::Count(args) => {
            let period = ReportPeriod::from_str(&args.period)?;
            let counts = service.get_anomaly_count(Some(period)).await?;
            print_anomaly_count(&counts, cli.format)
        }
        AnomaliesCommands::Settings => {
            resolve_columns::<AnomalySettingRecord>(cols.as_deref())?;
            let settings = service.get_anomaly_settings().await?;
            print_rows(&settings, cli.format, cols.as_deref())
        }
    }
}

pub async fn handle_security(
    cli: &Cli,
    service: &Site24x7Service,
    security: &SecurityArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();
    match &security.command {
        SecurityCommands::Posture(args) => {
            let report = service.get_security_posture(args.days_to_expiry).await?;
            print_security_posture(&report, cli.format)
        }
        SecurityCommands::Ssl(args) => {
            resolve_columns::<SslCertSecurityRecord>(cols.as_deref())?;
            let report = service.get_ssl_cert_report(args.days_to_expiry).await?;
            print_ssl_report(&report, cli.format, cols.as_deref())
        }
        SecurityCommands::Defacement => {
            resolve_columns::<DefacementItemRecord>(cols.as_deref())?;
            let report = service.get_website_defacement_report().await?;
            print_defacement_report(&report, cli.format, cols.as_deref())
        }
        SecurityCommands::Rbl => {
            let report = service.get_rbl_report().await?;
            print_rbl_report(&report, cli.format)
        }
        SecurityCommands::Brand => {
            resolve_columns::<BrandReputationItemRecord>(cols.as_deref())?;
            let report = service.get_brand_reputation_report().await?;
            print_brand_reputation_report(&report, cli.format, cols.as_deref())
        }
    }
}

pub async fn handle_org(
    cli: &Cli,
    service: &Site24x7Service,
    org: &OrgArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();
    match &org.command {
        OrgCommands::Tags => {
            resolve_columns::<TagRecord>(cols.as_deref())?;
            let tags = service.get_tags().await?;
            print_rows(&tags, cli.format, cols.as_deref())
        }
        OrgCommands::Rules => {
            resolve_columns::<ConfigRuleRecord>(cols.as_deref())?;
            let rules = service.get_rules().await?;
            print_rows(&rules, cli.format, cols.as_deref())
        }
        OrgCommands::Users => {
            resolve_columns::<UserRecord>(cols.as_deref())?;
            let users = service.get_users().await?;
            print_rows(&users, cli.format, cols.as_deref())
        }
        OrgCommands::Dashboards => {
            let (status_pages, views) = tokio::join!(
                service.get_status_dashboards(),
                service.get_dashboard_views()
            );
            let status_pages = status_pages?;
            let views = views?;
            if cli.format == OutputFormat::Json {
                write_json_stdout(&serde_json::json!({
                    "status_dashboards": status_pages,
                    "dashboard_views": views,
                }))
            } else {
                write_stdout_line("Status Dashboards:")?;
                print_rows::<StatusDashboardRecord>(&status_pages, cli.format, cols.as_deref())?;
                write_stdout_line("Custom Dashboard Views:")?;
                print_rows::<DashboardViewRecord>(&views, cli.format, cols.as_deref())
            }
        }
        OrgCommands::Context(args) => {
            let report = service
                .get_org_context(args.date.as_deref(), args.monitor.as_deref())
                .await?;
            print_org_context(&report, cli.format)
        }
    }
}

// ---------------------------------------------------------------------------
// Parsing helpers
// ---------------------------------------------------------------------------

fn parse_csv_statuses(raw: Option<&str>) -> Result<Vec<MonitorStatus>, AppError> {
    let Some(text) = raw else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        out.push(MonitorStatus::from_str(item)?);
    }
    Ok(out)
}

fn parse_csv_strings(raw: Option<&str>) -> Vec<String> {
    let Some(text) = raw else {
        return Vec::new();
    };
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}
