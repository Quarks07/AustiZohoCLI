use std::io::{self, BufRead, Write};

use rusqlite::Connection;
use serde::Serialize;

use crate::cli::{DocsListArgs, DocsShowArgs, IndexArgs, SearchArgs, UpdateArgs};
use crate::config::ConfigReport;
use crate::env::EnvSnapshot;
use crate::error::{self, AppError};
use crate::llm::{ChatBackendProvider, LlmProvider};
use crate::output::{self, OutputMode};
use crate::rag::AnswerMode;
use crate::rag::answer::{
    self as rag_answer, AnswerError, AnswerRequest, CONTEXT_BUDGET_CHARS, ChatBackend,
};
use crate::rag::render;
use crate::retrieval::embedder::EmbeddingProvider;
use crate::retrieval::search::{ChunkRetriever, SemanticRetriever};
use crate::services::{answer, docs, index, runtime, search, status, update};

const CHAT_BANNER: &str =
    "S247 chat \u{2014} ask about the Site24x7 docs. Type /help for commands, /exit to quit.\n\n";
const CHAT_PROMPT: &[u8] = b"s247> ";
const CHAT_HELP_HUMAN: &str = "Commands:\n  /help              Show this help message\n  /explain <topic>   Explain a Site24x7 feature from the docs\n  /exit              Quit chat (also /quit)\n\nEach question is answered on its own from the docs, with no memory of earlier turns.\n\n";
const SHELL_HELP_HUMAN: &str = "Commands:\n  /help              Show this help message\n  /status            Check setup, local docs, and AI backends\n  /update [N]        Crawl Site24x7 help docs (optional max pages N)\n  /index             Build embeddings for local chunks\n  /search <query>    Search indexed docs (or FTS5 fallback)\n  /docs [show <id>]  List stored docs or show doc <id>\n  /config            Show effective configuration\n  /explain <topic>   Explain a Site24x7 feature from the docs\n  /exit              Quit session (also /quit)\n\nEach question is answered on its own from the docs, with no memory of earlier turns.\n\n";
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

/// Runs `s247 chat` (or the default interactive REPL when `allow_unready_db` is true).
pub fn run(
    report: &ConfigReport,
    env: &EnvSnapshot,
    output_mode: OutputMode,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    interactive: bool,
    allow_unready_db: bool,
) -> Result<(), AppError> {
    let mut stderr = io::stderr().lock();
    if !allow_unready_db && (!interactive || matches!(output_mode, OutputMode::Json)) {
        let ctx = answer::prepare(report, env)?;
        let params = ChatParams {
            chat_model: &ctx.chat_model,
            configured_top_k: ctx.configured_top_k,
            min_score: ctx.min_score,
            output_mode,
            interactive,
        };
        let retriever = ctx.retriever();
        let llm = ctx.llm_provider();
        return run_with_providers(
            &ctx.conn,
            &retriever,
            &llm,
            &params,
            input,
            out,
            &mut stderr,
        );
    }

    run_shell(
        report,
        env,
        output_mode,
        input,
        out,
        &mut stderr,
        interactive,
    )
}

/// Runs the interactive terminal session used by bare `s247` and interactive `s247 chat`.
fn run_shell(
    report: &ConfigReport,
    env: &EnvSnapshot,
    output_mode: OutputMode,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
    interactive: bool,
) -> Result<(), AppError> {
    let show_chrome = interactive && matches!(output_mode, OutputMode::Human);
    if show_chrome {
        if !write_bytes_or_stop(out, CHAT_BANNER.as_bytes())? {
            return Ok(());
        }
        if runtime::open_read(report)?.is_none()
            && !write_bytes_or_stop(
                out,
                b"No local docs yet. Type /update to download docs, or /status to check setup.\n\n",
            )?
        {
            return Ok(());
        }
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
                    let ok = match output_mode {
                        OutputMode::Human => write_bytes_or_stop(out, SHELL_HELP_HUMAN.as_bytes())?,
                        OutputMode::Json => write_help(out, output_mode)?,
                    };
                    if !ok {
                        return Ok(());
                    }
                }
                "/status" if arg.is_empty() => {
                    let rep = status::collect_status_with_env(report, env);
                    let rendered = match output_mode {
                        OutputMode::Human => rep.render_human(),
                        OutputMode::Json => output::render_json(&rep)?,
                    };
                    if !write_bytes_or_stop(out, rendered.as_bytes())? {
                        return Ok(());
                    }
                }
                "/config" if arg.is_empty() => {
                    let rendered = match output_mode {
                        OutputMode::Human => report.render_human(),
                        OutputMode::Json => output::render_json(&report.to_json())?,
                    };
                    if !write_bytes_or_stop(out, rendered.as_bytes())? {
                        return Ok(());
                    }
                }
                "/update" => {
                    let max_pages = if arg.is_empty() {
                        None
                    } else {
                        match arg.parse::<u32>().ok().filter(|n| *n >= 1) {
                            Some(n) => Some(n),
                            None => {
                                if !write_usage(out, output_mode, "Usage: /update [max_pages]")? {
                                    return Ok(());
                                }
                                continue;
                            }
                        }
                    };
                    let args = UpdateArgs {
                        seeds: Vec::new(),
                        seed_file: None,
                        dry_run: false,
                        max_pages,
                        max_depth: None,
                        force: false,
                    };
                    if !run_shell_result(
                        update::run(report, &args, output_mode),
                        output_mode,
                        out,
                        err_out,
                    )? {
                        return Ok(());
                    }
                }
                "/index" if arg.is_empty() => {
                    let args = IndexArgs {
                        batch_size: 16,
                        force: false,
                        dry_run: false,
                    };
                    if !run_shell_result(
                        index::run(report, &args, output_mode),
                        output_mode,
                        out,
                        err_out,
                    )? {
                        return Ok(());
                    }
                }
                "/search" if !arg.is_empty() => {
                    let args = SearchArgs {
                        query: arg.to_owned(),
                        top_k: None,
                        threshold: None,
                    };
                    if !run_shell_result(
                        search::run(report, &args, output_mode),
                        output_mode,
                        out,
                        err_out,
                    )? {
                        return Ok(());
                    }
                }
                "/search" => {
                    if !write_usage(out, output_mode, "Usage: /search <query>")? {
                        return Ok(());
                    }
                }
                "/docs" => {
                    let res = parse_docs_subcommand(arg).and_then(|sub| match sub {
                        DocsSub::List => Ok(docs::list(
                            report,
                            &DocsListArgs {
                                limit: 50,
                                status: None,
                            },
                            output_mode,
                        )?),
                        DocsSub::Show(id) => {
                            Ok(docs::show(report, &DocsShowArgs { id }, output_mode, 0)?)
                        }
                    });
                    match res {
                        Ok(text) => {
                            if !write_bytes_or_stop(out, text.as_bytes())? {
                                return Ok(());
                            }
                        }
                        Err(DocsParseOrApp::Usage(msg)) => {
                            if !write_usage(out, output_mode, msg)? {
                                return Ok(());
                            }
                        }
                        Err(DocsParseOrApp::App(err)) => {
                            if !emit_turn_error(err, output_mode, out, err_out)? {
                                return Ok(());
                            }
                        }
                    }
                }
                "/explain" if !arg.is_empty() => {
                    if !run_lazy_answer(
                        report,
                        env,
                        arg,
                        AnswerMode::Explain,
                        output_mode,
                        out,
                        err_out,
                    )? {
                        return Ok(());
                    }
                }
                "/explain" => {
                    if !write_usage(out, output_mode, "Usage: /explain <topic>")? {
                        return Ok(());
                    }
                }
                _ => {
                    if !write_usage(out, output_mode, "Unknown command. Type /help.")? {
                        return Ok(());
                    }
                }
            }
            continue;
        }

        if !run_lazy_answer(
            report,
            env,
            trimmed,
            AnswerMode::Ask,
            output_mode,
            out,
            err_out,
        )? {
            return Ok(());
        }
    }

    Ok(())
}

enum DocsSub {
    List,
    Show(i64),
}

enum DocsParseOrApp {
    Usage(&'static str),
    App(AppError),
}

impl From<AppError> for DocsParseOrApp {
    fn from(value: AppError) -> Self {
        Self::App(value)
    }
}

fn parse_docs_subcommand(arg: &str) -> Result<DocsSub, DocsParseOrApp> {
    let trimmed = arg.trim();
    if trimmed.is_empty() || trimmed == "list" {
        return Ok(DocsSub::List);
    }
    if let Some(rest) = trimmed.strip_prefix("show")
        && (rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        let id_str = rest.trim();
        let Ok(id) = id_str.parse::<i64>() else {
            return Err(DocsParseOrApp::Usage("Usage: /docs [list|show <id>]"));
        };
        if id < 1 {
            return Err(DocsParseOrApp::Usage("Usage: /docs [list|show <id>]"));
        }
        return Ok(DocsSub::Show(id));
    }
    Err(DocsParseOrApp::Usage("Usage: /docs [list|show <id>]"))
}

fn run_shell_result(
    res: Result<String, AppError>,
    mode: OutputMode,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<bool, AppError> {
    match res {
        Ok(text) => write_bytes_or_stop(out, text.as_bytes()),
        Err(err) => emit_turn_error(err, mode, out, err_out),
    }
}

fn run_lazy_answer(
    report: &ConfigReport,
    env: &EnvSnapshot,
    question: &str,
    mode: AnswerMode,
    output_mode: OutputMode,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<bool, AppError> {
    let ctx = match answer::prepare(report, env) {
        Ok(ctx) => ctx,
        Err(err) => return emit_turn_error(err, output_mode, out, err_out),
    };
    let params = ChatParams {
        chat_model: &ctx.chat_model,
        configured_top_k: ctx.configured_top_k,
        min_score: ctx.min_score,
        output_mode,
        interactive: false,
    };
    let retriever = ctx.retriever();
    let llm = ctx.llm_provider();
    run_turn_with_providers(
        &ctx.conn, &retriever, &llm, &params, question, mode, out, err_out,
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
    let retriever = SemanticRetriever(embedder);
    let llm = ChatBackendProvider(chat);
    run_with_providers(conn, &retriever, &llm, params, input, out, err_out)
}

/// Runs the stateless chat loop with injected [`ChunkRetriever`] and [`LlmProvider`].
pub fn run_with_providers(
    conn: &Connection,
    retriever: &dyn ChunkRetriever,
    llm: &dyn LlmProvider,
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
                    if !run_turn_with_providers(
                        conn,
                        retriever,
                        llm,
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

        if !run_turn_with_providers(
            conn,
            retriever,
            llm,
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
fn run_turn_with_providers(
    conn: &Connection,
    retriever: &dyn ChunkRetriever,
    llm: &dyn LlmProvider,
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
        OutputMode::Human => rag_answer::answer_with(conn, retriever, llm, &req, out),
        OutputMode::Json => {
            let mut sink = io::sink();
            rag_answer::answer_with(conn, retriever, llm, &req, &mut sink)
        }
    };

    match result {
        Ok(res) => {
            tracing::info!(
                mode = ?mode,
                inference = res.view.inference.as_json_str(),
                model = %res.view.model,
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
            emit_turn_error(app_err, params.output_mode, out, err_out)
        }
    }
}

fn emit_turn_error(
    app_err: AppError,
    mode: OutputMode,
    out: &mut dyn Write,
    err_out: &mut dyn Write,
) -> Result<bool, AppError> {
    match mode {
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
