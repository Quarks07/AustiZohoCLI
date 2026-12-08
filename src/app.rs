use std::io::{self, IsTerminal};

use crate::cli::{Cli, Command, ConfigCommand, DocsCommand};
use crate::config::{self, CliConfigOverrides};
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::output::{self, OutputMode};
use crate::rag::AnswerMode;
use crate::services;

/// Dispatches a parsed CLI command to its service and renders output for `stdout`.
pub fn dispatch(cli: Cli, env: &EnvSnapshot) -> Result<String, AppError> {
    let mode = if cli.global.json {
        OutputMode::Json
    } else {
        OutputMode::Human
    };
    let verbose = cli.global.verbose;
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
        Command::Update(args) => {
            let cfg = config::load(&overrides, env)?;
            services::update::run(&cfg, &args, mode)
        }
        Command::Docs(docs_args) => {
            let cfg = config::load(&overrides, env)?;
            match docs_args.command {
                DocsCommand::List(args) => services::docs::list(&cfg, &args, mode),
                DocsCommand::Show(args) => services::docs::show(&cfg, &args, mode, verbose),
            }
        }
        Command::Index(args) => {
            let cfg = config::load(&overrides, env)?;
            services::index::run(&cfg, &args, mode)
        }
        Command::Search(args) => {
            let cfg = config::load(&overrides, env)?;
            services::search::run(&cfg, &args, mode)
        }
        Command::Ask(args) => {
            let cfg = config::load(&overrides, env)?;
            services::answer::run(&cfg, &args.question, AnswerMode::Ask, args.top_k, mode)
        }
        Command::Explain(args) => {
            let cfg = config::load(&overrides, env)?;
            services::answer::run(&cfg, &args.topic, AnswerMode::Explain, None, mode)
        }
        Command::Chat => {
            let cfg = config::load(&overrides, env)?;
            let mut stdin = io::stdin().lock();
            let mut stdout = io::stdout().lock();
            let interactive = io::stdin().is_terminal();
            services::chat::run(&cfg, mode, &mut stdin, &mut stdout, interactive)?;
            Ok(String::new())
        }
    }
}
