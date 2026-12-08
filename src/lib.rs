pub mod app;
pub mod cli;
pub mod config;
pub mod crawler;
pub mod env;
pub mod error;
pub mod hashing;
pub mod llm;
pub mod logging;
pub mod mcp;
pub mod ollama;
pub mod output;
pub mod rag;
pub mod retrieval;
pub mod services;
pub mod storage;

use std::ffi::OsString;

use clap::Parser;

use crate::cli::Cli;
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::output::OutputMode;

/// Result of executing `s247` before writing to stdout/stderr.
pub enum RunOutcome {
    Clap(clap::Error),
    Success { stdout: String, mode: OutputMode },
    Error { error: AppError, mode: OutputMode },
}

/// Parses CLI arguments, initializes logging, and runs the selected command.
pub fn run(args: impl IntoIterator<Item = OsString>, env: &EnvSnapshot) -> RunOutcome {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => return RunOutcome::Clap(err),
    };

    let mode = if cli.global.json {
        OutputMode::Json
    } else {
        OutputMode::Human
    };

    if let Err(err) = logging::init(cli.global.verbose, cli.global.quiet, env) {
        return RunOutcome::Error {
            error: err.into(),
            mode,
        };
    }

    match app::dispatch(cli, env) {
        Ok(stdout) => RunOutcome::Success { stdout, mode },
        Err(error) => RunOutcome::Error { error, mode },
    }
}
