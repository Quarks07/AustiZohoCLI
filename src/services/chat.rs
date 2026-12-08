use std::io::{self, BufRead, Write};

use rusqlite::Connection;
use serde::Serialize;

use crate::config::ConfigReport;
use crate::error::{self, AppError};
use crate::output::{self, OutputMode};
use crate::rag::AnswerMode;
use crate::rag::answer::{
    self as rag_answer, AnswerError, AnswerRequest, CONTEXT_BUDGET_CHARS, ChatBackend,
};
use crate::rag::render;
use crate::retrieval::embedder::EmbeddingProvider;
use crate::services::answer;

const CHAT_BANNER: &str =
    "S247 chat \u{2014} ask about the Site24x7 docs. Type /help for commands, /exit to quit.\n\n";
const CHAT_PROMPT: &[u8] = b"s247> ";
const CHAT_HELP_HUMAN: &str = "Commands:\n  /help              Show this help message\n  /explain <topic>   Explain a Site24x7 feature from the docs\n  /exit              Quit chat (also /quit)\n\nEach question is answered on its own from the docs, with no memory of earlier turns.\n\n";
const CHAT_STATELESS_NOTE: &str =
    "Each question is answered on its own from the docs, with no memory of earlier turns.";

/// Settings for an interactive or piped chat loop.
pub struct ChatParams<'a> {
    pub chat_model: &'a str,
    pub configured_top_k: u32,
    pub min_score: f64,
    pub output_mode: OutputMode,
    pub interactive: bool,
}

#[derive(Serialize)]
struct ChatHelpJson<'a> {
    help: ChatHelpBody<'a>,
}

#[derive(Serialize)]
struct ChatHelpBody<'a> {
    commands: [&'a str; 3],
    stateless: bool,
    note: &'a str,
}

#[derive(Serialize)]
struct ChatErrorJson {
    error: ChatErrorBody,
}

#[derive(Serialize)]
struct ChatErrorBody {
    kind: &'static str,
    message: String,
}

/// Runs the stateless `s247 chat` REPL against the local knowledge base and Ollama.
pub fn run(
    report: &ConfigReport,
    output_mode: OutputMode,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    interactive: bool,
) -> Result<(), AppError> {
    let ctx = answer::prepare(report)?;
    let mut stderr = io::stderr().lock();
    let params = ChatParams {
        chat_model: &ctx.chat_model,
        configured_top_k: ctx.configured_top_k,
        min_score: ctx.min_score,
        output_mode,
        interactive,
    };
    run_with_backends(
        &ctx.conn,
        &ctx.embedder,
        &ctx.client,
        &params,
        input,
        out,
        &mut stderr,
    )
}

/// Runs the stateless chat loop with injected retrieval/chat backends and streams.
pub fn run_with_backends(
    conn: &Connection,
    embedder: &dyn EmbeddingProvider,
    chat: &dyn ChatBackend,
    params: &ChatParams<'_>,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<(), AppError> {
    let show_chrome = params.interactive && matches!(params.output_mode, OutputMode::Human);
    if show_chrome && !write_bytes_or_stop(out, CHAT_BANNER.as_bytes())? {
        return Ok(());
    }

    let mut line = String::new();
    loop {
        if show_chrome && !write_bytes_or_stop(out, CHAT_PROMPT)? {
            return Ok(());
        }

        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with('/') {
            let (cmd, arg) = match trimmed.split_once(char::is_whitespace) {
                Some((cmd, rest)) => (cmd, rest.trim()),
                None => (trimmed, ""),
            };
            match cmd {
                "/exit" | "/quit" if arg.is_empty() => break,
                "/help" if arg.is_empty() => {
                    if !write_help(out, params.output_mode)? {
                        return Ok(());
                    }
                }
                "/explain" if !arg.is_empty() => {
                    if !run_turn(
                        conn,
                        embedder,
                        chat,
                        params,
                        arg,
                        AnswerMode::Explain,
                        out,
                        err_out,
                    )? {
                        return Ok(());
                    }
                }
                "/explain" => {
                    if !write_usage(out, params.output_mode, "Usage: /explain <topic>")? {
                        return Ok(());
                    }
                }
                _ => {
                    if !write_usage(out, params.output_mode, "Unknown command. Type /help.")? {
                        return Ok(());
                    }
                }
            }
            continue;
        }

        if !run_turn(
            conn,
            embedder,
            chat,
            params,
            trimmed,
            AnswerMode::Ask,
            out,
            err_out,
        )? {
            return Ok(());
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_turn(
    conn: &Connection,
    embedder: &dyn EmbeddingProvider,
    chat: &dyn ChatBackend,
    params: &ChatParams<'_>,
    question: &str,
    mode: AnswerMode,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<bool, AppError> {
    let top_k = answer::effective_top_k(mode, params.configured_top_k, None);
    let stream = matches!(params.output_mode, OutputMode::Human);
    let req = AnswerRequest {
        question,
        mode,
        top_k,
        min_score: params.min_score,
        chat_model: params.chat_model,
        budget_chars: CONTEXT_BUDGET_CHARS,
        stream,
    };

    let result = match params.output_mode {
        OutputMode::Human => rag_answer::answer(conn, embedder, chat, &req, out),
        OutputMode::Json => {
            let mut sink = io::sink();
            rag_answer::answer(conn, embedder, chat, &req, &mut sink)
        }
    };

    match result {
        Ok(res) => {
            tracing::info!(
                mode = ?mode,
                llm_called = res.llm_called,
                eval_count = ?res.eval_count,
                removed_citations = res.removed_citations,
                removed_urls = res.removed_urls,
                "chat turn completed"
            );
            match params.output_mode {
                OutputMode::Human => write_bytes_or_stop(out, b"\n"),
                OutputMode::Json => write_json_or_stop(out, &render::render_json(&res.view)),
            }
        }
        Err(AnswerError::Io(io_err)) if output::is_broken_pipe(&io_err) => Ok(false),
        Err(err) => {
            let app_err = answer::map_answer_error(err);
            match params.output_mode {
                OutputMode::Human => {
                    let text = error::format_human_error(&app_err);
                    let _ = output::write_bytes(err_out, text.as_bytes());
                    Ok(true)
                }
                OutputMode::Json => {
                    let envelope = ChatErrorJson {
                        error: ChatErrorBody {
                            kind: app_err.kind(),
                            message: app_err.to_string(),
                        },
                    };
                    write_json_or_stop(out, &envelope)
                }
            }
        }
    }
}

fn write_help(out: &mut dyn Write, mode: OutputMode) -> Result<bool, AppError> {
    match mode {
        OutputMode::Human => write_bytes_or_stop(out, CHAT_HELP_HUMAN.as_bytes()),
        OutputMode::Json => write_json_or_stop(
            out,
            &ChatHelpJson {
                help: ChatHelpBody {
                    commands: ["/help", "/explain <topic>", "/exit"],
                    stateless: true,
                    note: CHAT_STATELESS_NOTE,
                },
            },
        ),
    }
}

fn write_usage(out: &mut dyn Write, mode: OutputMode, msg: &str) -> Result<bool, AppError> {
    match mode {
        OutputMode::Human => {
            let line = format!("{msg}\n");
            write_bytes_or_stop(out, line.as_bytes())
        }
        OutputMode::Json => write_json_or_stop(
            out,
            &ChatErrorJson {
                error: ChatErrorBody {
                    kind: "usage",
                    message: msg.to_owned(),
                },
            },
        ),
    }
}

fn write_bytes_or_stop(out: &mut dyn Write, bytes: &[u8]) -> Result<bool, AppError> {
    match output::write_bytes(out, bytes) {
        Ok(()) => Ok(true),
        Err(err) if output::is_broken_pipe(&err) => Ok(false),
        Err(err) => Err(AppError::Io(err)),
    }
}

fn write_json_or_stop<T: Serialize + ?Sized>(
    out: &mut dyn Write,
    value: &T,
) -> Result<bool, AppError> {
    match output::write_json(out, value) {
        Ok(()) => Ok(true),
        Err(err) if output::is_broken_pipe(&err) => Ok(false),
        Err(err) => Err(AppError::Io(err)),
    }
}
