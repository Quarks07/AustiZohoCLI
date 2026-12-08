use std::error::Error as StdError;
use std::io::{self, Write};
use std::process::ExitCode;

use serde::Serialize;
use thiserror::Error;

use crate::config::ConfigError;
use crate::crawler::error::CrawlError;
use crate::llm::claude::ClaudeError;
use crate::logging::LogFilterError;
use crate::ollama::OllamaError;
use crate::output::{self, OutputMode};
use crate::retrieval::embedder::EmbedError;
use crate::services::lock::LockError;
use crate::storage::StorageError;

/// Top-level application error mapped to process exit codes and output formats.
#[derive(Debug, Error)]
pub enum AppError {
    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    LogFilter(#[from] LogFilterError),

    #[error(transparent)]
    Ollama(#[from] OllamaError),

    #[error(transparent)]
    Claude(#[from] ClaudeError),

    #[error(transparent)]
    Io(#[from] io::Error),

    #[error(transparent)]
    Storage(#[from] StorageError),

    #[error(transparent)]
    Lock(#[from] LockError),

    #[error(transparent)]
    Crawl(#[from] CrawlError),

    #[error(transparent)]
    Embed(#[from] EmbedError),

    #[error("{what} {id} not found")]
    NotFound { what: &'static str, id: i64 },

    /// A prerequisite is missing (no database, no embeddings, model not installed).
    /// `message` names the problem and the exact command that fixes it.
    #[error("{message}")]
    NotReady { message: String },

    #[error("`s247 {command}` is not implemented yet (planned for {milestone})")]
    NotImplemented {
        command: &'static str,
        milestone: &'static str,
    },
}

impl AppError {
    /// Returns the CLI exit code for this error.
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::NotImplemented { .. } => ExitCode::from(3),
            Self::Config(_)
            | Self::LogFilter(_)
            | Self::Ollama(_)
            | Self::Claude(_)
            | Self::Io(_)
            | Self::Storage(_)
            | Self::Lock(_)
            | Self::Crawl(_)
            | Self::Embed(_)
            | Self::NotFound { .. }
            | Self::NotReady { .. } => ExitCode::from(1),
        }
    }

    /// Returns the JSON error `kind` discriminator.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Config(_) | Self::LogFilter(_) => "config",
            Self::Ollama(_) => "ollama",
            Self::Claude(_) => "claude",
            Self::Io(_) => "io",
            Self::Storage(_) => "storage",
            Self::Lock(_) => "busy",
            Self::Crawl(_) => "crawl",
            Self::Embed(_) => "embedding",
            Self::NotFound { .. } => "not_found",
            Self::NotReady { .. } => "not_ready",
            Self::NotImplemented { .. } => "not_implemented",
        }
    }
}

#[derive(Serialize)]
struct JsonErrorEnvelope {
    error: JsonErrorBody,
}

#[derive(Serialize)]
struct JsonErrorBody {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    milestone: Option<&'static str>,
    message: String,
}

/// Formats an `AppError` for human stderr output, including its source chain.
pub fn format_human_error(err: &AppError) -> String {
    let mut out = format!("error: {err}\n");
    let mut current = err.source();
    while let Some(cause) = current {
        let cause_text = cause.to_string();
        // Many messages already embed their source's text; print each cause only once.
        if !out.contains(&cause_text) {
            out.push_str(&format!("  caused by: {cause_text}\n"));
        }
        current = cause.source();
    }
    out
}

/// Writes an `AppError` to `stdout` (JSON mode) or `stderr` (human mode).
pub fn write_app_error(
    err: &AppError,
    mode: OutputMode,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> io::Result<()> {
    match mode {
        OutputMode::Human => {
            let text = format_human_error(err);
            output::write_bytes(stderr, text.as_bytes())
        }
        OutputMode::Json => {
            let (command, milestone) = match err {
                AppError::NotImplemented { command, milestone } => {
                    (Some(*command), Some(*milestone))
                }
                _ => (None, None),
            };
            let envelope = JsonErrorEnvelope {
                error: JsonErrorBody {
                    kind: err.kind(),
                    command,
                    milestone,
                    message: err.to_string(),
                },
            };
            output::write_json(stdout, &envelope)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppError, format_human_error, write_app_error};
    use crate::output::OutputMode;
    use std::io;
    use std::process::ExitCode;

    #[test]
    fn not_implemented_formats_human_and_json() {
        let err = AppError::NotImplemented {
            command: "search",
            milestone: "M3",
        };
        assert_eq!(err.exit_code(), ExitCode::from(3));
        assert_eq!(
            format_human_error(&err),
            "error: `s247 search` is not implemented yet (planned for M3)\n"
        );

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        write_app_error(&err, OutputMode::Json, &mut stdout, &mut stderr).expect("write");
        assert!(stderr.is_empty());
        let parsed: serde_json::Value = serde_json::from_slice(&stdout).expect("valid JSON error");
        assert_eq!(parsed["error"]["kind"], "not_implemented");
        assert_eq!(parsed["error"]["command"], "search");
        assert_eq!(parsed["error"]["milestone"], "M3");
        assert_eq!(
            parsed["error"]["message"],
            "`s247 search` is not implemented yet (planned for M3)"
        );
    }

    #[test]
    fn io_error_walks_source_chain_in_human_mode() {
        let inner = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
        let err = AppError::Io(inner);
        assert_eq!(err.exit_code(), ExitCode::from(1));

        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        write_app_error(&err, OutputMode::Human, &mut stdout, &mut stderr).expect("write");
        assert!(stdout.is_empty());
        assert_eq!(String::from_utf8_lossy(&stderr), "error: denied\n");
    }

    #[test]
    fn cause_already_in_message_is_not_repeated() {
        let parse_err = match toml::from_str::<toml::Table>("[ollama\n") {
            Err(e) => e,
            Ok(_) => panic!("expected a TOML parse error"),
        };
        let err = AppError::Config(crate::config::ConfigError::ParseFile {
            path: "/tmp/config.toml".into(),
            source: parse_err,
        });
        let text = format_human_error(&err);
        assert!(text.starts_with("error: failed to parse config file /tmp/config.toml: "));
        assert!(!text.contains("caused by"), "{text}");
    }
}
