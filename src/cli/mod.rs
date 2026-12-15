pub mod args;
pub mod format;
pub mod handlers;

use crate::config::AppConfig;
use crate::error::AppError;

use self::args::{Cli, Commands};
use self::handlers::{
    build_service, handle_auth, handle_dashboard, handle_events, handle_mcp, handle_monitors,
    handle_rca, handle_reports,
};

/// Dispatches the parsed CLI command to its corresponding handler.
pub async fn dispatch(cli: Cli) -> Result<(), AppError> {
    self::format::set_force_pretty_json(cli.pretty);
    match &cli.command {
        Commands::Auth(auth_args) => handle_auth(&cli, auth_args).await,
        Commands::Monitors(monitors_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = build_service(&cli, &config, true)?;
            handle_monitors(&cli, &service, monitors_args).await
        }
        Commands::Dashboard(dashboard_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = build_service(&cli, &config, true)?;
            handle_dashboard(&cli, &service, dashboard_args).await
        }
        Commands::Events(events_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = build_service(&cli, &config, true)?;
            handle_events(&cli, &service, events_args).await
        }
        Commands::Reports(reports_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = build_service(&cli, &config, true)?;
            handle_reports(&cli, &service, reports_args).await
        }
        Commands::Rca(rca_args) => {
            let config = AppConfig::load(cli.dc)?;
            let service = build_service(&cli, &config, true)?;
            handle_rca(&cli, &service, rca_args).await
        }
        Commands::Mcp => {
            let config = AppConfig::load(cli.dc)?;
            handle_mcp(&cli, &config).await
        }
    }
}
