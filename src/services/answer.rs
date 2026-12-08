use std::io;
use std::time::Duration;

use rusqlite::Connection;

use crate::config::{ConfigReport, LlmBackend};
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::llm::claude::{ClaudeCliClient, ClaudeCliConfig};
use crate::llm::routing::RoutedLlmProvider;
use crate::ollama::{self, OllamaClient};
use crate::output::{self, OutputMode};
use crate::rag::AnswerMode;
use crate::rag::answer::{self as rag_answer, AnswerError, AnswerRequest, CONTEXT_BUDGET_CHARS};
use crate::rag::render;
use crate::retrieval::embedder::{EmbedError, OllamaEmbedder};
use crate::retrieval::search::{ChunkRetriever, HybridFallbackRetriever, RetrievalOutcome};
use crate::services::runtime;
use crate::storage::embeddings;

const EXPLAIN_MIN_TOP_K: u32 = 8;

/// Verified database, Ollama client, Claude CLI discovery, and retrieval settings for `ask`, `explain`, and `chat`.
pub(crate) struct AnswerContext {
    pub conn: Connection,
    pub client: OllamaClient,
    pub embedder: OllamaEmbedder,
    pub claude: Option<ClaudeCliClient>,
    pub llm_backend: LlmBackend,
    pub local_only: bool,
    pub has_embeddings: bool,
    pub chat_model: String,
    pub configured_top_k: u32,
    pub min_score: f64,
}

impl AnswerContext {
    pub(crate) fn llm_provider(&self) -> RoutedLlmProvider<'_> {
        RoutedLlmProvider {
            backend: self.llm_backend,
            local_only: self.local_only,
            claude: self.claude.as_ref(),
            ollama: Some(&self.client),
        }
    }

    pub(crate) fn retriever(&self) -> ContextRetriever<'_> {
        ContextRetriever {
            embedder: &self.embedder,
            has_embeddings: self.has_embeddings,
            can_fts_fallback: self
                .claude
                .as_ref()
                .is_some_and(ClaudeCliClient::is_available)
                && !self.local_only
                && self.llm_backend != LlmBackend::Ollama,
        }
    }
}

pub(crate) struct ContextRetriever<'a> {
    embedder: &'a OllamaEmbedder,
    has_embeddings: bool,
    can_fts_fallback: bool,
}

impl ChunkRetriever for ContextRetriever<'_> {
    fn retrieve(
        &self,
        conn: &Connection,
        query: &str,
        top_k: usize,
    ) -> Result<RetrievalOutcome, EmbedError> {
        let hybrid = HybridFallbackRetriever {
            embedder: Some(self.embedder),
            has_embeddings: self.has_embeddings,
            threshold: None,
            allow_single_term_or: false,
        };
        if self.can_fts_fallback {
            hybrid.retrieve(conn, query, top_k)
        } else {
            let hits =
                crate::retrieval::search::search_chunks(conn, self.embedder, query, top_k, None)?;
            Ok(RetrievalOutcome {
                mode: crate::retrieval::search::RetrievalMode::Semantic,
                hits,
            })
        }
    }
}

/// Verifies local database, embedding/FTS readiness, and available LLM backend before answering.
pub(crate) fn prepare(report: &ConfigReport, env: &EnvSnapshot) -> Result<AnswerContext, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        return Err(AppError::NotReady {
            message: runtime::NO_DATABASE_HINT.to_owned(),
        });
    };

    let embedding_model = &report.config.ollama.embedding_model;
    let cov = embeddings::coverage(&conn, embedding_model, None)?;
    if cov.active_chunks == 0 {
        return Err(AppError::NotReady {
            message: "No active documentation chunks stored yet. Run `s247 update` first."
                .to_owned(),
        });
    }

    let llm_backend = report.config.effective_llm_backend();
    let local_only = report.config.llm.local_only;
    let claude = if local_only || llm_backend == LlmBackend::Ollama {
        None
    } else {
        Some(ClaudeCliClient::discover(
            ClaudeCliConfig {
                command: report.config.llm.claude_command.clone(),
                model: report.config.llm.claude_model.clone(),
                timeout: Duration::from_secs(report.config.llm.claude_timeout_secs),
            },
            env,
        ))
    };

    let claude_ready = claude.as_ref().is_some_and(ClaudeCliClient::is_available);

    match llm_backend {
        LlmBackend::Claude => {
            if !claude_ready {
                return Err(AppError::NotReady {
                    message: format!(
                        "Claude CLI executable `{}` was not found on PATH. Install Claude Code or pass --local-only.",
                        report.config.llm.claude_command
                    ),
                });
            }
        }
        LlmBackend::Auto | LlmBackend::Ollama => {
            if cov.current == 0 && !claude_ready {
                return Err(AppError::NotReady {
                    message: format!(
                        "No embeddings for model `{embedding_model}` yet. Run `s247 index` first."
                    ),
                });
            }
        }
    }

    let client = runtime::ollama_client(report)?;
    let chat_model = &report.config.ollama.chat_model;
    if llm_backend == LlmBackend::Ollama || (llm_backend == LlmBackend::Auto && !claude_ready) {
        let installed = client.list_models()?;
        if !ollama::has_model(&installed, chat_model) {
            return Err(AppError::NotReady {
                message: format!(
                    "Chat model `{chat_model}` is not installed in Ollama. Fix: ollama pull {chat_model}"
                ),
            });
        }
    }

    let embedder = OllamaEmbedder::new(client.clone(), embedding_model.as_str());
    Ok(AnswerContext {
        conn,
        client,
        embedder,
        claude,
        llm_backend,
        local_only,
        has_embeddings: cov.current > 0,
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
    env: &EnvSnapshot,
    question: &str,
    mode: AnswerMode,
    top_k: Option<u32>,
    output_mode: OutputMode,
) -> Result<String, AppError> {
    let ctx = prepare(report, env)?;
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

    let retriever = ctx.retriever();
    let provider = ctx.llm_provider();

    let result = match output_mode {
        OutputMode::Human => {
            let mut stdout = io::stdout().lock();
            rag_answer::answer_with(&ctx.conn, &retriever, &provider, &req, &mut stdout)
        }
        OutputMode::Json => {
            let mut sink = io::sink();
            rag_answer::answer_with(&ctx.conn, &retriever, &provider, &req, &mut sink)
        }
    }
    .map_err(map_answer_error)?;

    let source_scores: Vec<f64> = result.view.sources.iter().map(|s| s.score).collect();
    tracing::info!(
        mode = ?mode,
        inference = result.view.inference.as_json_str(),
        model = %result.view.model,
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
        AnswerError::Claude(e) => AppError::Claude(e),
        AnswerError::Unavailable(message) => AppError::NotReady { message },
        AnswerError::Io(e) => AppError::Io(e),
    }
}
