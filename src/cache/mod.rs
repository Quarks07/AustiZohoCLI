use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::str::FromStr;

use chrono::{DateTime, Utc};

use crate::api::client::{
    FLEET_DISK_CACHE_TTL_SECS, cache_scope_slug_for_base, default_cache_dir,
    read_fleet_disk_cache_at, read_monitors_disk_cache_at,
};
use crate::api::endpoints::{
    build_config_only_monitor_records_sync, build_enriched_monitor_records_sync,
    build_monitor_groups_sync, compute_dashboard_by_group_sync, compute_dashboard_by_type_sync,
    compute_dashboard_overview_sync,
};
use crate::api::models::{RawCurrentStatusData, RawMonitorGroup};
use crate::api::ops_runner::{CatalogRunResult, PlannedCatalogRequest};
use crate::api::query::{
    DashboardSortField, MonitorFilter, MonitorSortField, SortOrder, filter_monitors, paginate,
    sort_monitors,
};
use crate::catalog::{catalog, filter_operations, find_operation, render_request_path};
use crate::cli::args::{
    Cli, Commands, DashboardCommands, DomainOpsCommands, MonitorsArgs, MonitorsCommands,
    OpsCommands, OpsRunArgs,
};
use crate::cli::format::{print_dashboard_overview, print_paginated, print_rows, resolve_columns};
use crate::cli::ops_format::{
    OpsDomainRow, OpsSummaryRow, print_catalog_run_result, print_ops_describe, print_ops_domains,
    print_ops_list,
};
use crate::config::AppConfig;
use crate::error::AppError;

/// Attempts to fulfill `cli` completely synchronously **without** constructing a Tokio runtime
/// or initializing `reqwest` / Keychain IPC:
/// - Offline catalog exploration (`ops domains | list | search | describe`, `<domain> list-ops`)
/// - Safe dry-run write previews (`ops run` / `<domain> run` on write ops without `--confirm`,
///   and numeric `monitors suspend|activate|poll-now` without `--confirm`)
/// - Warm 30-second disk cache hits (`dashboard overview|noc|by-group|by-type`, `monitors list`,
///   `monitors groups`) when `!cli.mock && !cli.refresh`
///
/// Returns `Ok(Some(()))` if handled synchronously, or `Ok(None)` if the async Tokio path is needed.
pub fn try_run_sync_command(cli: &Cli) -> Result<Option<()>, AppError> {
    let cols = cli.parsed_columns();
    match &cli.command {
        Commands::Ops(ops_args) => match &ops_args.command {
            OpsCommands::Domains => {
                resolve_columns::<OpsDomainRow>(cols.as_deref())?;
                let cat = catalog();
                let mut rows = Vec::with_capacity(cat.domains.len());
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
                print_ops_domains(&paged, cli.format, cols.as_deref())?;
                Ok(Some(()))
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
                print_ops_list(&paged, cli.format, cols.as_deref())?;
                Ok(Some(()))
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
                print_ops_list(&paged, cli.format, cols.as_deref())?;
                Ok(Some(()))
            }
            OpsCommands::Describe(desc_args) => {
                let op = find_operation(&desc_args.operation_id, None).ok_or_else(|| {
                    AppError::ResourceNotFound(format!(
                        "Catalog operation '{}' not found. Run `s247 ops search <keyword>` to discover IDs.",
                        desc_args.operation_id
                    ))
                })?;
                print_ops_describe(op, cli.format)?;
                Ok(Some(()))
            }
            OpsCommands::Run(run_args) => try_sync_dry_run_ops(cli, None, run_args),
        },
        Commands::Servers(a) => try_sync_domain(cli, "servers", a),
        Commands::Cloud(a) => try_sync_domain(cli, "cloud", a),
        Commands::Network(a) => try_sync_domain(cli, "network", a),
        Commands::Ncm(a) => try_sync_domain(cli, "ncm", a),
        Commands::Netflow(a) => try_sync_domain(cli, "netflow", a),
        Commands::Ipam(a) => try_sync_domain(cli, "ipam", a),
        Commands::Rum(a) => try_sync_domain(cli, "rum", a),
        Commands::Apm(a) => try_sync_domain(cli, "apm", a),
        Commands::Applogs(a) => try_sync_domain(cli, "applogs", a),
        Commands::Pollers(a) => try_sync_domain(cli, "pollers", a),
        Commands::Tickets(a) => try_sync_domain(cli, "tickets", a),
        Commands::Msp(a) => try_sync_domain(cli, "msp", a),
        Commands::Bu(a) => try_sync_domain(cli, "bu", a),
        Commands::Monitors(mon_args) => {
            if let Some(res) = try_sync_monitor_dry_run(cli, mon_args)? {
                return Ok(Some(res));
            }
            if cli.mock || cli.refresh {
                return Ok(None);
            }
            try_sync_monitors_from_disk(cli, mon_args)
        }
        Commands::Dashboard(dash_args) => {
            if cli.mock || cli.refresh {
                return Ok(None);
            }
            try_sync_dashboard_from_disk(cli, dash_args)
        }
        _ => Ok(None),
    }
}

fn try_sync_domain(
    cli: &Cli,
    domain: &str,
    args: &crate::cli::args::DomainOpsArgs,
) -> Result<Option<()>, AppError> {
    match &args.command {
        DomainOpsCommands::ListOps => {
            let cols = cli.parsed_columns();
            resolve_columns::<OpsSummaryRow>(cols.as_deref())?;
            let ops = filter_operations(Some(domain), None, false, false, None);
            let rows: Vec<OpsSummaryRow> = ops.into_iter().map(OpsSummaryRow::from).collect();
            let paged = paginate(rows, cli.page, cli.limit);
            print_ops_list(&paged, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        DomainOpsCommands::Run(run_args) => try_sync_dry_run_ops(cli, Some(domain), run_args),
        DomainOpsCommands::List => Ok(None),
    }
}

fn try_sync_dry_run_ops(
    cli: &Cli,
    domain_hint: Option<&str>,
    run_args: &OpsRunArgs,
) -> Result<Option<()>, AppError> {
    if run_args.confirm {
        return Ok(None);
    }
    let op = find_operation(&run_args.operation_id, domain_hint).ok_or_else(|| {
        AppError::ResourceNotFound(format!(
            "Catalog operation '{}' not found. Run 's247 ops search <keyword>' to discover operation IDs.",
            run_args.operation_id
        ))
    })?;
    if !op.is_write {
        return Ok(None);
    }

    let path_params = parse_kv_pairs_sync(&run_args.path_params, "--path")?;
    let query_params = parse_kv_pairs_sync(&run_args.query_params, "--query")?;
    let body = parse_json_body_sync(run_args.body.as_deref())?;
    let rendered_path = render_request_path(op, &path_params, &query_params)?;
    let zaaid_clean = cli
        .zaaid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let res = CatalogRunResult {
        operation_id: op.id.clone(),
        domain: op.domain.clone(),
        method: op.method.clone(),
        path: rendered_path.clone(),
        executed: false,
        dry_run: true,
        http_status: None,
        data: None,
        alert: None,
        planned_request: Some(PlannedCatalogRequest {
            method: op.method.clone(),
            path: rendered_path,
            zaaid: zaaid_clean,
            body,
        }),
        summary: Some(format!(
            "Dry-run preview only for mutating operation '{}'. Re-run with --confirm (CLI) or dry_run=false + confirm=true (MCP) to execute.",
            op.id
        )),
    };
    print_catalog_run_result(&res, cli.format)?;
    Ok(Some(()))
}

fn try_sync_monitor_dry_run(cli: &Cli, mon_args: &MonitorsArgs) -> Result<Option<()>, AppError> {
    let (op_id, method, action_word, id_or_name, confirm) = match &mon_args.command {
        MonitorsCommands::Suspend {
            id_or_name,
            confirm,
        } => (
            "monitors.suspend",
            "PUT",
            "suspend",
            id_or_name.as_str(),
            *confirm,
        ),
        MonitorsCommands::Activate {
            id_or_name,
            confirm,
        } => (
            "monitors.activate",
            "PUT",
            "activate",
            id_or_name.as_str(),
            *confirm,
        ),
        MonitorsCommands::PollNow {
            id_or_name,
            confirm,
        } => (
            "monitors.poll_now",
            "GET",
            "poll_now",
            id_or_name.as_str(),
            *confirm,
        ),
        _ => return Ok(None),
    };
    if confirm {
        return Ok(None);
    }
    let trimmed = id_or_name.trim();
    if trimmed.is_empty() || (!trimmed.chars().all(|c| c.is_ascii_digit()) && !cli.mock) {
        return Ok(None);
    }
    let path = format!("/monitors/{action_word}/{trimmed}");
    let res = CatalogRunResult {
        operation_id: op_id.to_string(),
        domain: "crud".to_string(),
        method: method.to_string(),
        path: path.clone(),
        executed: false,
        dry_run: true,
        http_status: None,
        data: None,
        alert: None,
        planned_request: Some(PlannedCatalogRequest {
            method: method.to_string(),
            path,
            zaaid: None,
            body: None,
        }),
        summary: Some(format!(
            "Dry-run preview for '{op_id}' on monitor '{trimmed}'. Pass --confirm to execute."
        )),
    };
    print_catalog_run_result(&res, cli.format)?;
    Ok(Some(()))
}

struct DiskFleetState {
    dir: std::path::PathBuf,
    slug: String,
    current: RawCurrentStatusData,
    fetched_at: DateTime<Utc>,
}

fn load_disk_fleet_state(cli: &Cli) -> Result<Option<DiskFleetState>, AppError> {
    let Some(dir) = default_cache_dir() else {
        return Ok(None);
    };
    let config = AppConfig::load(cli.dc)?;
    let slug = cache_scope_slug_for_base(config.dc.api_base_url());
    let Some((current, fetched_at)) = read_fleet_disk_cache_at::<RawCurrentStatusData>(
        &dir,
        &slug,
        "current_status_slim",
        FLEET_DISK_CACHE_TTL_SECS,
    )
    .or_else(|| {
        read_fleet_disk_cache_at::<RawCurrentStatusData>(
            &dir,
            &slug,
            "current_status",
            FLEET_DISK_CACHE_TTL_SECS,
        )
    }) else {
        return Ok(None);
    };
    Ok(Some(DiskFleetState {
        dir,
        slug,
        current,
        fetched_at,
    }))
}

fn load_groups_map_disk(dir: &Path, slug: &str) -> Option<HashMap<String, String>> {
    read_fleet_disk_cache_at::<Vec<RawMonitorGroup>>(
        dir,
        slug,
        "monitor_groups",
        FLEET_DISK_CACHE_TTL_SECS,
    )
    .map(|(groups, _)| {
        groups
            .into_iter()
            .map(|g| (g.group_id, g.display_name))
            .collect()
    })
}

fn try_sync_monitors_from_disk(
    cli: &Cli,
    mon_args: &crate::cli::args::MonitorsArgs,
) -> Result<Option<()>, AppError> {
    let cols = cli.parsed_columns();
    match &mon_args.command {
        MonitorsCommands::List(args) => {
            let mut statuses = Vec::new();
            if let Some(raw) = args.status.as_deref() {
                for item in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    statuses.push(crate::api::MonitorStatus::from_str(item)?);
                }
            }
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

            if args.config_only {
                let Some(dir) = default_cache_dir() else {
                    return Ok(None);
                };
                let Some(raw_cfgs) = read_monitors_disk_cache_at(&dir.join("monitors_cache.json"))
                else {
                    return Ok(None);
                };
                let config = AppConfig::load(cli.dc)?;
                let slug = cache_scope_slug_for_base(config.dc.api_base_url());
                let group_map = load_groups_map_disk(&dir, &slug).unwrap_or_default();
                let mut records = build_config_only_monitor_records_sync(raw_cfgs, &group_map);
                records = filter_monitors(records, &filter);
                sort_monitors(&mut records, sort_by, order);
                let page = paginate(records, cli.page, cli.limit);
                print_paginated(&page, cli.format, cols.as_deref())?;
                return Ok(Some(()));
            }

            let Some(state) = load_disk_fleet_state(cli)? else {
                return Ok(None);
            };
            let raw_cfgs = read_monitors_disk_cache_at(&state.dir.join("monitors_cache.json"));
            let extra_groups = load_groups_map_disk(&state.dir, &state.slug);
            let records = build_enriched_monitor_records_sync(
                &state.current,
                raw_cfgs.as_deref(),
                extra_groups.as_ref(),
            );
            let mut filtered = filter_monitors(records, &filter);
            sort_monitors(&mut filtered, sort_by, order);
            let mut page = paginate(filtered, cli.page, cli.limit);
            page.cache_hit = Some(true);
            page.fetched_at = Some(state.fetched_at.to_rfc3339());
            print_paginated(&page, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        MonitorsCommands::Groups => {
            let Some(state) = load_disk_fleet_state(cli)? else {
                return Ok(None);
            };
            let Some((raw_groups, _)) = read_fleet_disk_cache_at::<Vec<RawMonitorGroup>>(
                &state.dir,
                &state.slug,
                "monitor_groups",
                FLEET_DISK_CACHE_TTL_SECS,
            ) else {
                return Ok(None);
            };
            let rows = build_monitor_groups_sync(&state.current, Some(raw_groups));
            print_rows(&rows, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        _ => Ok(None),
    }
}

fn try_sync_dashboard_from_disk(
    cli: &Cli,
    dash_args: &crate::cli::args::DashboardArgs,
) -> Result<Option<()>, AppError> {
    let cols = cli.parsed_columns();
    let Some(state) = load_disk_fleet_state(cli)? else {
        return Ok(None);
    };
    let raw_cfgs = read_monitors_disk_cache_at(&state.dir.join("monitors_cache.json"));
    let extra_groups = load_groups_map_disk(&state.dir, &state.slug);

    match &dash_args.command {
        DashboardCommands::Overview(scope) => {
            resolve_columns::<crate::api::MonitorRecord>(cols.as_deref())?;
            let monitors = build_enriched_monitor_records_sync(
                &state.current,
                raw_cfgs.as_deref(),
                extra_groups.as_ref(),
            );
            let overview = compute_dashboard_overview_sync(
                monitors,
                scope.only_issues,
                scope.group.as_deref(),
                true,
                state.fetched_at,
            );
            print_dashboard_overview(&overview, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        DashboardCommands::Noc(scope) => {
            resolve_columns::<crate::api::MonitorRecord>(cols.as_deref())?;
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
            let records = build_enriched_monitor_records_sync(
                &state.current,
                raw_cfgs.as_deref(),
                extra_groups.as_ref(),
            );
            let mut filtered = filter_monitors(records, &filter);
            sort_monitors(&mut filtered, sort_by, order);
            let mut page = paginate(filtered, cli.page, cli.limit);
            page.cache_hit = Some(true);
            page.fetched_at = Some(state.fetched_at.to_rfc3339());
            print_paginated(&page, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        DashboardCommands::ByGroup => {
            let Some(groups_map) = extra_groups else {
                return Ok(None);
            };
            resolve_columns::<crate::api::DashboardGroupSummary>(cols.as_deref())?;
            let (sort_by, order) = match cli.sort.as_deref() {
                Some(col) => (
                    DashboardSortField::from_str(col)?,
                    SortOrder::from_desc_flag(cli.desc),
                ),
                None => (DashboardSortField::Down, SortOrder::Desc),
            };
            let monitors = build_enriched_monitor_records_sync(
                &state.current,
                raw_cfgs.as_deref(),
                Some(&groups_map),
            );
            let rows = compute_dashboard_by_group_sync(monitors, &groups_map, sort_by, order);
            print_rows(&rows, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
        DashboardCommands::ByType => {
            resolve_columns::<crate::api::DashboardGroupSummary>(cols.as_deref())?;
            let (sort_by, order) = match cli.sort.as_deref() {
                Some(col) => (
                    DashboardSortField::from_str(col)?,
                    SortOrder::from_desc_flag(cli.desc),
                ),
                None => (DashboardSortField::Down, SortOrder::Desc),
            };
            let monitors = build_enriched_monitor_records_sync(
                &state.current,
                raw_cfgs.as_deref(),
                extra_groups.as_ref(),
            );
            let rows = compute_dashboard_by_type_sync(monitors, sort_by, order);
            print_rows(&rows, cli.format, cols.as_deref())?;
            Ok(Some(()))
        }
    }
}

fn parse_kv_pairs_sync(
    items: &[String],
    flag_name: &str,
) -> Result<BTreeMap<String, String>, AppError> {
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

fn parse_json_body_sync(raw: Option<&str>) -> Result<Option<serde_json::Value>, AppError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::client::cache_scope_slug_for_base;
    use clap::Parser;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn sync_fast_path_handles_offline_catalog_and_dry_runs_without_tokio() {
        let domains_cli = Cli::try_parse_from(["s247", "ops", "domains", "--format", "json"])
            .expect("parse ops domains");
        assert!(matches!(try_run_sync_command(&domains_cli), Ok(Some(()))));

        let dry_cli = Cli::try_parse_from([
            "s247",
            "ops",
            "run",
            "org.tags.create",
            "--body",
            r#"{"tag_name":"prod"}"#,
            "--format",
            "json",
        ])
        .expect("parse ops run dry");
        assert!(matches!(try_run_sync_command(&dry_cli), Ok(Some(()))));

        let confirmed_cli = Cli::try_parse_from([
            "s247",
            "ops",
            "run",
            "org.tags.create",
            "--confirm",
            "--format",
            "json",
        ])
        .expect("parse ops run confirm");
        assert!(matches!(try_run_sync_command(&confirmed_cli), Ok(None)));

        let suspend_dry = Cli::try_parse_from([
            "s247",
            "monitors",
            "suspend",
            "77012000000004049",
            "--format",
            "json",
        ])
        .expect("parse monitor suspend dry");
        assert!(matches!(try_run_sync_command(&suspend_dry), Ok(Some(()))));
    }

    #[test]
    fn sync_disk_cache_reads_fresh_fleet_payload_without_tokio() {
        let dir = std::env::temp_dir().join(format!("s247_sync_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let slug = cache_scope_slug_for_base("https://www.site24x7.in/api");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let cache_file = dir.join(format!("current_status_slim_{slug}.json"));
        let sample = serde_json::json!({
            "cached_at_unix_secs": now,
            "fetched_at": Utc::now().to_rfc3339(),
            "payload": {
                "monitors": [{
                    "monitor_id": "101",
                    "name": "Home",
                    "monitor_type": "URL",
                    "status": 1,
                    "response_time": 42.0
                }],
                "monitor_groups": [],
                "alarms": [],
                "outages": []
            }
        });
        std::fs::write(&cache_file, serde_json::to_vec(&sample).expect("serialize"))
            .expect("write");
        let loaded = read_fleet_disk_cache_at::<RawCurrentStatusData>(
            &dir,
            &slug,
            "current_status_slim",
            30,
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(loaded.is_some());
        let (data, _) = loaded.expect("disk cache hit");
        assert_eq!(data.monitors.len(), 1);
        assert_eq!(data.monitors[0].monitor_id, "101");
    }
}
