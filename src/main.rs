use clap::Parser;
use tracing_subscriber::EnvFilter;

use s247::cli;
use s247::cli::args::Cli;
use s247::error::AppError;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let parsed = Cli::parse();
    init_tracing(parsed.verbose);

    if let Err(err) = cli::dispatch(parsed).await {
        if matches!(&err, AppError::Io(io_err) if io_err.kind() == std::io::ErrorKind::BrokenPipe) {
            std::process::exit(0);
        }
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}

/// Initializes structured tracing strictly to `stderr` so `stdout` stays clean for `json`/`csv` output.
fn init_tracing(verbose: bool) {
    let default_level = if verbose { "debug" } else { "warn" };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_level));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}
