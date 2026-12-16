pub mod args;
pub mod format;
pub mod handlers;
pub mod ops_format;
pub mod phase1_format;

use std::mem::ManuallyDrop;

use crate::config::AppConfig;
use crate::error::AppError;

use self::args::{Cli, Commands};
use self::handlers::{
    build_service, handle_anomalies, handle_auth, handle_daemon, handle_dashboard,
    handle_domain_ops, handle_events, handle_mcp, handle_monitors, handle_ops, handle_org,
    handle_problems, handle_rca, handle_reports, handle_security,
};

/// Synchronous zero-Tokio fast path for offline catalog commands, dry-run previews,
/// and fresh 30-second disk-cache hits.
pub fn try_dispatch_sync(cli: &Cli) -> Result<Option<()>, AppError> {
    self::format::set_force_pretty_json(cli.pretty);
    crate::cache::try_run_sync_command(cli)
}

/// Dispatches the parsed CLI command to its corresponding async handler.
///
/// Each one-shot command keeps its service in `ManuallyDrop`: the process exits right after
/// printing, so freeing the cached fleet and payloads first would only cost time (and, with
/// mimalloc purging eagerly, one `madvise` per freed page). The OS reclaims it all at exit.
pub async fn dispatch(cli: Cli) -> Result<(), AppError> {
    self::format::set_force_pretty_json(cli.pretty);
    match &cli.command {
        Commands::Auth(auth_args) => handle_auth(&cli, auth_args).await,
        Commands::Monitors(monitors_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_monitors(&cli, &service, monitors_args).await
        }
        Commands::Dashboard(dashboard_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_dashboard(&cli, &service, dashboard_args).await
        }
        Commands::Events(events_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_events(&cli, &service, events_args).await
        }
        Commands::Reports(reports_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_reports(&cli, &service, reports_args).await
        }
        Commands::Rca(rca_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_rca(&cli, &service, rca_args).await
        }
        Commands::Problems(problems_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_problems(&cli, &service, problems_args).await
        }
        Commands::Anomalies(anomalies_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_anomalies(&cli, &service, anomalies_args).await
        }
        Commands::Security(security_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_security(&cli, &service, security_args).await
        }
        Commands::Org(org_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = ManuallyDrop::new(build_service(&cli, &config, true)?);
            handle_org(&cli, &service, org_args).await
        }
        Commands::Ops(ops_args) => {
            let config = AppConfig::load(cli.dc)?;
            let needs_auth = matches!(ops_args.command, self::args::OpsCommands::Run(_));
            let service = ManuallyDrop::new(build_service(&cli, &config, needs_auth)?);
            handle_ops(&cli, &service, ops_args).await
        }
        Commands::Servers(a) => dispatch_domain(&cli, "servers", a).await,
        Commands::Cloud(a) => dispatch_domain(&cli, "cloud", a).await,
        Commands::Network(a) => dispatch_domain(&cli, "network", a).await,
        Commands::Ncm(a) => dispatch_domain(&cli, "ncm", a).await,
        Commands::Netflow(a) => dispatch_domain(&cli, "netflow", a).await,
        Commands::Ipam(a) => dispatch_domain(&cli, "ipam", a).await,
        Commands::Rum(a) => dispatch_domain(&cli, "rum", a).await,
        Commands::Apm(a) => dispatch_domain(&cli, "apm", a).await,
        Commands::Applogs(a) => dispatch_domain(&cli, "applogs", a).await,
        Commands::Pollers(a) => dispatch_domain(&cli, "pollers", a).await,
        Commands::Tickets(a) => dispatch_domain(&cli, "tickets", a).await,
        Commands::Msp(a) => dispatch_domain(&cli, "msp", a).await,
        Commands::Bu(a) => dispatch_domain(&cli, "bu", a).await,
        Commands::Mcp(mcp_args) => {
            let config = AppConfig::load(cli.dc)?;
            handle_mcp(&cli, &config, mcp_args).await
        }
        Commands::Daemon(daemon_args) => handle_daemon(&cli, daemon_args).await,
    }
}

async fn dispatch_domain(
    cli: &Cli,
    domain: &str,
    domain_args: &self::args::DomainOpsArgs,
) -> Result<(), AppError> {
    let config = AppConfig::load(cli.dc)?;
    let needs_auth = !matches!(domain_args.command, self::args::DomainOpsCommands::ListOps);
    let service = ManuallyDrop::new(build_service(cli, &config, needs_auth)?);
    handle_domain_ops(cli, &service, domain, domain_args).await
}
