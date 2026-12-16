use clap::Parser;
use mimalloc::MiMalloc;

use s247::api::AccountAlert;
use s247::cli;
use s247::cli::args::{Cli, OutputFormat};
use s247::error::AppError;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

fn main() {
    // Parse CLI first so --help and --version exit immediately without initializing tracing or Tokio.
    let parsed = Cli::parse();
    init_tracing(parsed.verbose);
    let output_format = parsed.format;

    let result = match cli::try_dispatch_sync(&parsed) {
        Ok(Some(())) => Ok(()),
        Ok(None) => match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt.block_on(cli::dispatch(parsed)),
            Err(err) => Err(AppError::Other(anyhow::anyhow!(
                "Failed to build async runtime: {err}"
            ))),
        },
        Err(err) => Err(err),
    };

    if let Err(err) = result {
        if matches!(&err, AppError::Io(io_err) if io_err.kind() == std::io::ErrorKind::BrokenPipe) {
            std::process::exit(0);
        }
        eprintln!("Error: {err}");
        if let Some(alert) = AccountAlert::from_app_error(&err, "cli", "request")
            && matches!(
                alert.alert_code.as_str(),
                "SCOPE_MISSING"
                    | "INTERNAL_API_RESTRICTED"
                    | "PORTAL_TYPE_UNSUPPORTED"
                    | "PLAN_OR_LICENSE_REQUIRED"
                    | "RATE_LIMITED"
            )
        {
            if output_format == OutputFormat::Json {
                if let Ok(json_str) = serde_json::to_string(&alert) {
                    eprintln!("{json_str}");
                }
            } else {
                eprintln!("\n{}", alert.render_terminal_panel());
            }
        }
        std::process::exit(1);
    }
}

/// Initializes structured tracing strictly to `stderr` so `stdout` stays clean for `json`/`csv` output.
fn init_tracing(verbose: bool) {
    if std::env::var_os("RUST_LOG").is_some() {
        let default_level = if verbose { "debug" } else { "warn" };
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(default_level));

        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_writer(std::io::stderr)
            .with_target(false)
            .try_init();
    } else {
        let max_level = if verbose {
            tracing::level_filters::LevelFilter::DEBUG
        } else {
            tracing::level_filters::LevelFilter::WARN
        };

        let _ = tracing_subscriber::fmt()
            .with_max_level(max_level)
            .with_writer(std::io::stderr)
            .with_target(false)
            .try_init();
    }
}
