use std::io;

use rusqlite::Connection;

use crate::config::ConfigReport;
use crate::error::AppError;
use crate::ollama::{self, OllamaClient};
use crate::output::{self, OutputMode};
use crate::rag::AnswerMode;
use crate::rag::answer::{self as rag_answer, AnswerError, AnswerRequest, CONTEXT_BUDGET_CHARS};
use crate::rag::render;
use crate::retrieval::embedder::OllamaEmbedder;
use crate::services::runtime;
use crate::storage::embeddings;

const EXPLAIN_MIN_TOP_K: u32 = 8;

/// Verified database, Ollama client, embedder, and retrieval settings for `ask`, `explain`, and `chat`.
pub(crate) struct AnswerContext {
    pub conn: Connection,
    pub client: OllamaClient,
    pub embedder: OllamaEmbedder,
    pub chat_model: String,
    pub configured_top_k: u32,
    pub min_score: f64,
}

/// Verifies local database, embedding index, and chat model availability before answering.
pub(crate) fn prepare(report: &ConfigReport) -> Result<AnswerContext, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        return Err(AppError::NotReady {
            message: runtime::NO_DATABASE_HINT.to_owned(),
        });
    };

    let embedding_model = &report.config.ollama.embedding_model;
    let cov = embeddings::coverage(&conn, embedding_model, None)?;
    if cov.current == 0 {
        return Err(AppError::NotReady {
            message: format!(
                "No embeddings for model `{embedding_model}` yet. Run `s247 index` first."
            ),
        });
    }

    let client = runtime::ollama_client(report)?;
    let chat_model = &report.config.ollama.chat_model;
    let installed = client.list_models()?;
    if !ollama::has_model(&installed, chat_model) {
        return Err(AppError::NotReady {
            message: format!(
                "Chat model `{chat_model}` is not installed in Ollama. Fix: ollama pull {chat_model}"
            ),
        });
    }

    let embedder = OllamaEmbedder::new(client.clone(), embedding_model.as_str());
    Ok(AnswerContext {
        conn,
        client,
        embedder,
        chat_model: chat_model.clone(),
        configured_top_k: report.config.retrieval.top_k,
        min_score: report.config.retrieval.min_score,
    })
}

pub(crate) fn effective_top_k(
    mode: AnswerMode,
    configured_top_k: u32,
    top_k: Option<u32>,
) -> usize {
    match mode {
        AnswerMode::Ask => top_k.unwrap_or(configured_top_k),
        AnswerMode::Explain => top_k.unwrap_or(configured_top_k.max(EXPLAIN_MIN_TOP_K)),
    }
    .clamp(1, 50) as usize
}

/// Answers a question or explains a Site24x7 feature from indexed documentation (`s247 ask` / `s247 explain`).
pub fn run(
    report: &ConfigReport,
    question: &str,
    mode: AnswerMode,
    top_k: Option<u32>,
    output_mode: OutputMode,
) -> Result<String, AppError> {
    let ctx = prepare(report)?;
    let effective_top_k = effective_top_k(mode, ctx.configured_top_k, top_k);

    let stream = matches!(output_mode, OutputMode::Human);
    let req = AnswerRequest {
        question,
        mode,
        top_k: effective_top_k,
        min_score: ctx.min_score,
        chat_model: &ctx.chat_model,
        budget_chars: CONTEXT_BUDGET_CHARS,
        stream,
    };

    let result = match output_mode {
        OutputMode::Human => {
            let mut stdout = io::stdout().lock();
            rag_answer::answer(&ctx.conn, &ctx.embedder, &ctx.client, &req, &mut stdout)
        }
        OutputMode::Json => {
            let mut sink = io::sink();
            rag_answer::answer(&ctx.conn, &ctx.embedder, &ctx.client, &req, &mut sink)
        }
    }
    .map_err(map_answer_error)?;

    let source_scores: Vec<f64> = result.view.sources.iter().map(|s| s.score).collect();
    tracing::info!(
        mode = ?mode,
        scores = ?source_scores,
        llm_called = result.llm_called,
        eval_count = ?result.eval_count,
        removed_citations = result.removed_citations,
        removed_urls = result.removed_urls,
        "answer completed"
    );

    match output_mode {
        OutputMode::Human => Ok(String::new()),
        OutputMode::Json => Ok(output::render_json(&render::render_json(&result.view))?),
    }
}

pub(crate) fn map_answer_error(err: AnswerError) -> AppError {
    match err {
        AnswerError::Embed(e) => AppError::Embed(e),
        AnswerError::Ollama(e) => AppError::Ollama(e),
        AnswerError::Io(e) => AppError::Io(e),
    }
}
