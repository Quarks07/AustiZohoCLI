use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::api::query::paginate;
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
use crate::catalog::{catalog, default_list_operation, filter_operations, find_operation};
use crate::config::{AppConfig, DataCenter};
use crate::error::AppError;

use super::args::{
    AnomaliesArgs, AnomaliesCommands, AuthArgs, AuthCommands, Cli, DaemonArgs, DaemonCommands,
    DashboardArgs, DashboardCommands, DomainOpsArgs, DomainOpsCommands, EventsArgs, EventsCommands,
    LoginArgs, McpArgs, MonitorsArgs, MonitorsCommands, OpsArgs, OpsCommands, OpsRunArgs, OrgArgs,
    OrgCommands, OutputFormat, ProblemsArgs, ProblemsCommands, RcaArgs, RcaAutomationCommands,
    RcaCommands, ReportsArgs, ReportsCommands, SecurityArgs, SecurityCommands, StatusArgs,
};
use super::format::{
    print_activity_attribution_report, print_alerting_audit_report, print_dashboard_overview,
    print_dependency_impact_summary, print_full_rca_report, print_it_automation_apply_result,
    print_it_automation_audit_report, print_maintenance_audit_report, print_monitor_detail,
    print_outage_pattern_analysis, print_paginated, print_rows, resolve_columns, write_json_stdout,
    write_stdout_line,
};
use super::ops_format::{
    OpsDomainRow, OpsSummaryRow, print_catalog_run_result, print_ops_describe, print_ops_domains,
    print_ops_list,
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

/// Launches the stdio MCP server (strictly non-interactive auth in live mode, with 30s GET cache).
pub async fn handle_mcp(cli: &Cli, config: &AppConfig, mcp_args: &McpArgs) -> Result<(), AppError> {
    let service = if cli.mock {
        Site24x7Service::with_rca_endpoints(Site24x7Client::mock(), config.rca_endpoints.clone())
    } else {
        let auth = Arc::new(AuthManager::new(config.clone())?);
        let client = Site24x7Client::live(auth, config.dc.api_base_url(), false)?
            .with_bypass_disk_cache(cli.refresh)
            .with_daemon_proxy(false)
            .with_response_cache_ttl(Some(std::time::Duration::from_secs(30)));
        Site24x7Service::with_rca_endpoints(client, config.rca_endpoints.clone())
    };
    let modules = parse_csv_strings(Some(&mcp_args.modules));
    crate::mcp::run_stdio_server(service, &modules).await
}

/// Manages the local keep-alive Unix domain socket agent (`s247 daemon start|stop|status`).
pub async fn handle_daemon(cli: &Cli, daemon_args: &DaemonArgs) -> Result<(), AppError> {
    match &daemon_args.command {
        DaemonCommands::Start {
            idle_timeout,
            foreground,
        } => {
            if *foreground {
                return crate::daemon::run_daemon_foreground(*idle_timeout, cli.dc).await;
            }
            let report = crate::daemon::start_daemon_detached(*idle_timeout, cli.dc).await?;
            print_daemon_report(&report, cli.format)
        }
        DaemonCommands::Stop => {
            let report = crate::daemon::stop_daemon().await?;
            print_daemon_report(&report, cli.format)
        }
        DaemonCommands::Status => {
            let report = crate::daemon::check_daemon_status().await;
            print_daemon_report(&report, cli.format)
        }
    }
}

fn print_daemon_report(
    report: &crate::daemon::DaemonStatusReport,
    format: OutputFormat,
) -> Result<(), AppError> {
    match format {
        OutputFormat::Json => write_json_stdout(report),
        OutputFormat::Csv => {
            write_stdout_line("running,pid,uptime_secs,cached_entries,socket_path,message")?;
            write_stdout_line(&format!(
                "{},{},{},{},\"{}\",\"{}\"",
                report.running,
                report.pid.map(|p| p.to_string()).unwrap_or_default(),
                report
                    .uptime_secs
                    .map(|u| u.to_string())
                    .unwrap_or_default(),
                report
                    .cached_entries
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
                report.socket_path.replace('"', "\"\""),
                report.message.replace('"', "\"\"")
            ))
        }
        OutputFormat::Table => {
            write_stdout_line(&report.message)?;
            write_stdout_line(&format!("Socket: {}", report.socket_path))
        }
    }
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
        MonitorsCommands::Suspend {
            id_or_name,
            confirm,
        } => {
            let res = service.suspend_monitor(id_or_name, *confirm).await?;
            print_catalog_run_result(&res, cli.format)
        }
        MonitorsCommands::Activate {
            id_or_name,
            confirm,
        } => {
            let res = service.activate_monitor(id_or_name, *confirm).await?;
            print_catalog_run_result(&res, cli.format)
        }
        MonitorsCommands::PollNow {
            id_or_name,
            confirm,
        } => {
            let res = service.poll_now_monitor(id_or_name, *confirm).await?;
            print_catalog_run_result(&res, cli.format)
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

/// Handles `s247 ops` 884-operation catalog discovery and safe execution.
pub async fn handle_ops(
    cli: &Cli,
    service: &Site24x7Service,
    args: &OpsArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();
    match &args.command {
        OpsCommands::Domains => {
            resolve_columns::<OpsDomainRow>(cols.as_deref())?;
            let cat = catalog();
            let mut rows = Vec::new();
            for (domain, total) in &cat.domains {
                let ops = filter_operations(Some(domain), None, false, false, None);
                let write_ops = ops.iter().filter(|op| op.is_write).count();
                let read_ops = ops.len().saturating_sub(write_ops);
                let scopes: BTreeSet<&str> = ops
                    .iter()
                    .map(|op| op.account_requirement.as_str())
                    .collect();
                let account_scope = scopes.into_iter().collect::<Vec<_>>().join(", ");
                rows.push(OpsDomainRow {
                    domain: domain.clone(),
                    total_ops: *total,
                    read_ops,
                    write_ops,
                    account_scope,
                });
            }
            let paged = paginate(rows, cli.page, cli.limit);
            print_ops_domains(&paged, cli.format, cols.as_deref())
        }
        OpsCommands::List(list_args) => {
            resolve_columns::<OpsSummaryRow>(cols.as_deref())?;
            let ops = filter_operations(
                list_args.domain.as_deref(),
                list_args.method.as_deref(),
                list_args.writes_only,
                list_args.reads_only,
                None,
            );
            let rows: Vec<OpsSummaryRow> = ops.into_iter().map(OpsSummaryRow::from).collect();
            let paged = paginate(rows, cli.page, cli.limit);
            print_ops_list(&paged, cli.format, cols.as_deref())
        }
        OpsCommands::Search(search_args) => {
            resolve_columns::<OpsSummaryRow>(cols.as_deref())?;
            let ops = filter_operations(
                search_args.domain.as_deref(),
                None,
                false,
                false,
                Some(&search_args.query),
            );
            let rows: Vec<OpsSummaryRow> = ops.into_iter().map(OpsSummaryRow::from).collect();
            let paged = paginate(rows, cli.page, cli.limit);
            print_ops_list(&paged, cli.format, cols.as_deref())
        }
        OpsCommands::Describe(desc_args) => {
            let op = find_operation(&desc_args.operation_id, None).ok_or_else(|| {
                AppError::ResourceNotFound(format!(
                    "Catalog operation '{}' not found. Run `s247 ops search <keyword>` to discover IDs.",
                    desc_args.operation_id
                ))
            })?;
            print_ops_describe(op, cli.format)
        }
        OpsCommands::Run(run_args) => execute_ops_run(cli, service, None, run_args).await,
    }
}

/// Handles domain shortcuts (`s247 servers`, `s247 cloud`, `s247 network`, `s247 msp`, etc.).
pub async fn handle_domain_ops(
    cli: &Cli,
    service: &Site24x7Service,
    domain: &str,
    args: &DomainOpsArgs,
) -> Result<(), AppError> {
    let cols = cli.parsed_columns();
    match &args.command {
        DomainOpsCommands::List => {
            let op = default_list_operation(domain).ok_or_else(|| {
                AppError::ResourceNotFound(format!(
                    "No default list operation registered for domain '{domain}'. Run `s247 {domain} list-ops`."
                ))
            })?;
            let res = service
                .execute_resolved_catalog_operation(
                    op,
                    &BTreeMap::new(),
                    &BTreeMap::new(),
                    None,
                    cli.zaaid.as_deref(),
                    Some(false),
                    Some(false),
                )
                .await?;
            print_catalog_run_result(&res, cli.format)
        }
        DomainOpsCommands::ListOps => {
            resolve_columns::<OpsSummaryRow>(cols.as_deref())?;
            let ops = filter_operations(Some(domain), None, false, false, None);
            let rows: Vec<OpsSummaryRow> = ops.into_iter().map(OpsSummaryRow::from).collect();
            let paged = paginate(rows, cli.page, cli.limit);
            print_ops_list(&paged, cli.format, cols.as_deref())
        }
        DomainOpsCommands::Run(run_args) => {
            execute_ops_run(cli, service, Some(domain), run_args).await
        }
    }
}

async fn execute_ops_run(
    cli: &Cli,
    service: &Site24x7Service,
    domain_hint: Option<&str>,
    run_args: &OpsRunArgs,
) -> Result<(), AppError> {
    let path_params = parse_kv_pairs(&run_args.path_params, "--path")?;
    let query_params = parse_kv_pairs(&run_args.query_params, "--query")?;
    let body = parse_json_body(run_args.body.as_deref())?;
    let res = service
        .execute_catalog_operation(
            &run_args.operation_id,
            domain_hint,
            &path_params,
            &query_params,
            body.as_ref(),
            cli.zaaid.as_deref(),
            Some(!run_args.confirm),
            Some(run_args.confirm),
        )
        .await?;
    print_catalog_run_result(&res, cli.format)
}

fn parse_kv_pairs(items: &[String], flag_name: &str) -> Result<BTreeMap<String, String>, AppError> {
    let mut map = BTreeMap::new();
    for raw in items {
        let Some((k, v)) = raw.split_once('=') else {
            return Err(AppError::InvalidArgument(format!(
                "Invalid {flag_name} value '{raw}'. Expected KEY=VALUE."
            )));
        };
        let key = k.trim();
        if key.is_empty() {
            return Err(AppError::InvalidArgument(format!(
                "Invalid {flag_name} value '{raw}'. Key cannot be empty."
            )));
        }
        map.insert(key.to_string(), v.to_string());
    }
    Ok(map)
}

fn parse_json_body(raw: Option<&str>) -> Result<Option<serde_json::Value>, AppError> {
    let Some(spec) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let text = if let Some(path) = spec.strip_prefix('@') {
        std::fs::read_to_string(path).map_err(|e| {
            AppError::InvalidArgument(format!("Failed to read --body file '{path}': {e}"))
        })?
    } else {
        spec.to_string()
    };
    let parsed: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| AppError::InvalidArgument(format!("Invalid JSON in --body: {e}")))?;
    Ok(Some(parsed))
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
