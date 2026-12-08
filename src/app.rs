use std::io::{self, IsTerminal};

use crate::cli::{Cli, Command, ConfigCommand, DocsCommand, LlmBackendArg};
use crate::config::{self, CliConfigOverrides, LlmBackend};
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::mcp;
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
        backend: cli.global.backend.map(|b| match b {
            LlmBackendArg::Auto => LlmBackend::Auto,
            LlmBackendArg::Claude => LlmBackend::Claude,
            LlmBackendArg::Ollama => LlmBackend::Ollama,
        }),
        local_only: cli.global.local_only,
    };

    match cli.command {
        None => {
            let cfg = config::load(&overrides, env)?;
            let mut stdin = io::stdin().lock();
            let mut stdout = io::stdout().lock();
            let interactive = io::stdin().is_terminal();
            services::chat::run(&cfg, env, mode, &mut stdin, &mut stdout, interactive, true)?;
            Ok(String::new())
        }
        Some(Command::Status) => {
            let cfg = config::load(&overrides, env)?;
            let report = services::status::collect_status_with_env(&cfg, env);
            match mode {
                OutputMode::Human => Ok(report.render_human()),
                OutputMode::Json => Ok(output::render_json(&report)?),
            }
        }
        Some(Command::Config(cfg_args)) => match cfg_args.command {
            ConfigCommand::Show => {
                let cfg = config::load(&overrides, env)?;
                match mode {
                    OutputMode::Human => Ok(cfg.render_human()),
                    OutputMode::Json => Ok(output::render_json(&cfg.to_json())?),
                }
            }
        },
        Some(Command::Update(args)) => {
            let cfg = config::load(&overrides, env)?;
            services::update::run(&cfg, &args, mode)
        }
        Some(Command::Docs(docs_args)) => {
            let cfg = config::load(&overrides, env)?;
            match docs_args.command {
                DocsCommand::List(args) => services::docs::list(&cfg, &args, mode),
                DocsCommand::Show(args) => services::docs::show(&cfg, &args, mode, verbose),
            }
        }
        Some(Command::Index(args)) => {
            let cfg = config::load(&overrides, env)?;
            services::index::run(&cfg, &args, mode)
        }
        Some(Command::Search(args)) => {
            let cfg = config::load(&overrides, env)?;
            services::search::run(&cfg, &args, mode)
        }
        Some(Command::Ask(args)) => {
            let cfg = config::load(&overrides, env)?;
            services::answer::run(&cfg, env, &args.question, AnswerMode::Ask, args.top_k, mode)
        }
        Some(Command::Explain(args)) => {
            let cfg = config::load(&overrides, env)?;
            services::answer::run(&cfg, env, &args.topic, AnswerMode::Explain, None, mode)
        }
        Some(Command::Chat) => {
            let cfg = config::load(&overrides, env)?;
            let mut stdin = io::stdin().lock();
            let mut stdout = io::stdout().lock();
            let interactive = io::stdin().is_terminal();
            services::chat::run(&cfg, env, mode, &mut stdin, &mut stdout, interactive, false)?;
            Ok(String::new())
        }
        Some(Command::Mcp) => {
            let cfg = config::load(&overrides, env)?;
            mcp::run(&cfg, env)?;
            Ok(String::new())
        }
    }
}
