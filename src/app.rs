use crate::cli::{Cli, Command, ConfigCommand, DocsCommand};
use crate::config::{self, CliConfigOverrides};
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::output::{self, OutputMode};
use crate::services;

/// Dispatches a parsed CLI command to its service and renders output for `stdout`.
pub fn dispatch(cli: Cli, env: &EnvSnapshot) -> Result<String, AppError> {
    let mode = if cli.global.json {
        OutputMode::Json
    } else {
        OutputMode::Human
    };
    let overrides = CliConfigOverrides {
        config_path: cli.global.config,
        data_dir: cli.global.data_dir,
        ollama_url: cli.global.ollama_url,
    };

    match cli.command {
        Command::Status => {
            let cfg = config::load(&overrides, env)?;
            let report = services::status::collect_status(&cfg);
            match mode {
                OutputMode::Human => Ok(report.render_human()),
                OutputMode::Json => Ok(output::render_json(&report)?),
            }
        }
        Command::Config(cfg_args) => match cfg_args.command {
            ConfigCommand::Show => {
                let cfg = config::load(&overrides, env)?;
                match mode {
                    OutputMode::Human => Ok(cfg.render_human()),
                    OutputMode::Json => Ok(output::render_json(&cfg.to_json())?),
                }
            }
        },
        Command::Update(_) => Err(AppError::NotImplemented {
            command: "update",
            milestone: "M2",
        }),
        Command::Docs(docs_args) => match docs_args.command {
            DocsCommand::List(_) => Err(AppError::NotImplemented {
                command: "docs list",
                milestone: "M2",
            }),
            DocsCommand::Show(_) => Err(AppError::NotImplemented {
                command: "docs show",
                milestone: "M2",
            }),
        },
        Command::Index(_) => Err(AppError::NotImplemented {
            command: "index",
            milestone: "M3",
        }),
        Command::Search(_) => Err(AppError::NotImplemented {
            command: "search",
            milestone: "M3",
        }),
        Command::Ask(_) => Err(AppError::NotImplemented {
            command: "ask",
            milestone: "M4",
        }),
        Command::Explain(_) => Err(AppError::NotImplemented {
            command: "explain",
            milestone: "M5",
        }),
        Command::Chat => Err(AppError::NotImplemented {
            command: "chat",
            milestone: "M5",
        }),
    }
}
