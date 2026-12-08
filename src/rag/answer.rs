use std::collections::BTreeSet;
use std::io::{self, Write};

use rusqlite::Connection;
use thiserror::Error;

use crate::llm::claude::ClaudeError;
use crate::llm::{ChatBackendProvider, InferenceBackend, LlmError, LlmOutcome, LlmProvider};
use crate::ollama::chat::{ChatOptions, ChatOutcome, ChatRequest};
use crate::ollama::{OllamaClient, OllamaError};
use crate::output;
use crate::rag::AnswerMode;
use crate::rag::citations::{ABSTAIN_SENTENCE, AnswerSanitizer, SanitizedAnswer, is_abstention};
use crate::rag::prompt::{ContextChunk, build_messages, new_nonce};
use crate::rag::render::{AnswerView, ResponseType, SourceView, render_footer, render_header};
use crate::retrieval::embedder::{EmbedError, EmbeddingProvider};
use crate::retrieval::search::{ChunkRetriever, RetrievalMode, SearchHit, SemanticRetriever};

/// Maximum documentation characters included across prompt excerpts.
pub const CONTEXT_BUDGET_CHARS: usize = 18_000;

/// Maximum number of closest documentation sections listed when abstaining.
pub const CLOSEST_SECTIONS: usize = 3;

/// Streaming chat generation backend abstracted for offline testing.
pub trait ChatBackend {
    fn chat_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<ChatOutcome, OllamaError>;
}

impl ChatBackend for OllamaClient {
    fn chat_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<ChatOutcome, OllamaError> {
        OllamaClient::chat_stream(self, req, on_delta)
    }
}

/// Parameters controlling retrieval, prompting, and output streaming for an answer.
pub struct AnswerRequest<'a> {
    pub question: &'a str,
    pub mode: AnswerMode,
    pub top_k: usize,
    pub min_score: f64,
    pub chat_model: &'a str,
    pub budget_chars: usize,
    pub stream: bool,
}

/// Rendered answer view together with grounding and token-usage telemetry.
#[derive(Debug, Clone, PartialEq)]
pub struct AnswerResult {
    pub view: AnswerView,
    pub llm_called: bool,
    pub removed_citations: u32,
    pub removed_urls: u32,
    pub eval_count: Option<u64>,
}

/// Errors returned while retrieving context, streaming LLM output, or writing results.
#[derive(Debug, Error)]
pub enum AnswerError {
    #[error(transparent)]
    Embed(#[from] EmbedError),

    #[error(transparent)]
    Ollama(#[from] OllamaError),

    #[error(transparent)]
    Claude(#[from] ClaudeError),

    #[error("{0}")]
    Unavailable(String),

    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Retrieves relevant chunks, streams or collects a grounded answer, and writes human output.
pub fn answer(
    conn: &Connection,
    embedder: &dyn EmbeddingProvider,
    chat: &dyn ChatBackend,
    req: &AnswerRequest<'_>,
    out: &mut dyn Write,
) -> Result<AnswerResult, AnswerError> {
    let retriever = SemanticRetriever(embedder);
    let provider = ChatBackendProvider(chat);
    answer_with(conn, &retriever, &provider, req, out)
}

/// Retrieves relevant chunks via `retriever`, generates via `llm`, and writes human output.
pub fn answer_with(
    conn: &Connection,
    retriever: &dyn ChunkRetriever,
    llm: &dyn LlmProvider,
    req: &AnswerRequest<'_>,
    out: &mut dyn Write,
) -> Result<AnswerResult, AnswerError> {
    let retrieval = retriever.retrieve(conn, req.question, req.top_k)?;
    let hits = retrieval.hits;
    let retrieval_scores: Vec<f64> = hits.iter().map(|hit| hit.score).collect();
    tracing::info!(
        mode = retrieval.mode.as_str(),
        hit_count = hits.len(),
        min_score = req.min_score,
        scores = ?retrieval_scores,
        "retrieval completed"
    );

    let relevant: Vec<&SearchHit> = match retrieval.mode {
        RetrievalMode::Semantic => hits
            .iter()
            .filter(|hit| hit.score >= req.min_score)
            .collect(),
        RetrievalMode::Fts5 => hits.iter().collect(),
    };

    if relevant.is_empty() {
        return abstain_without_llm(&hits, req, out);
    }

    let mut context_chunks = Vec::with_capacity(relevant.len());
    let mut numbered_sources = Vec::with_capacity(relevant.len());
    for (idx, hit) in relevant.iter().enumerate() {
        let id = rank_id(idx);
        context_chunks.push(ContextChunk {
            id,
            title: hit.title.clone(),
            section_path: hit.section_path.clone(),
            url: hit.url.clone(),
            content: hit.content.clone(),
        });
        numbered_sources.push(hit_to_source(id, hit));
    }

    let nonce = new_nonce();
    let prompt = build_messages(
        req.question,
        &context_chunks,
        req.mode,
        &nonce,
        req.budget_chars,
    );
    let allowed_ids: BTreeSet<u32> = prompt.included_ids.iter().copied().collect();
    let included_sources: Vec<SourceView> = numbered_sources
        .into_iter()
        .filter(|source| allowed_ids.contains(&source.id))
        .collect();
    let allowed_urls: BTreeSet<String> = included_sources
        .iter()
        .map(|source| source.url.clone())
        .collect();

    if req.stream {
        let header = render_header(req.mode);
        if !write_stream_bytes(out, header.as_bytes())? || !flush_stream(out)? {
            return Ok(AnswerResult {
                view: AnswerView {
                    question: req.question.to_owned(),
                    mode: req.mode,
                    body: String::new(),
                    response_type: ResponseType::DocumentationGrounded,
                    sources: included_sources,
                    model: req.chat_model.to_owned(),
                    inference: InferenceBackend::LocalOllama,
                },
                llm_called: false,
                removed_citations: 0,
                removed_urls: 0,
                eval_count: None,
            });
        }
    }

    let chat_req = ChatRequest {
        model: req.chat_model.to_owned(),
        messages: prompt.messages,
        options: ChatOptions::default(),
    };

    let mut sanitizer = AnswerSanitizer::new(&allowed_ids, &allowed_urls);
    let mut full_body = String::new();
    let mut on_delta = |delta: &str| -> io::Result<()> {
        let ready = sanitizer.push(delta);
        if !ready.is_empty() {
            if req.stream {
                out.write_all(ready.as_bytes())?;
                out.flush()?;
            }
            full_body.push_str(&ready);
        }
        Ok(())
    };

    let (outcome, pipe_broken) = match llm.generate_stream(&chat_req, &mut on_delta) {
        Ok(outcome) => (Some(outcome), false),
        Err(ref err) if err.is_broken_pipe() => (None, true),
        Err(err) => return Err(map_llm_error(err)),
    };

    let finished = sanitizer.finish();
    if pipe_broken {
        return Ok(build_result(
            req,
            full_body,
            included_sources,
            finished,
            outcome.as_ref(),
        ));
    }

    if !finished.text.is_empty() {
        if req.stream && !write_stream_bytes(out, finished.text.as_bytes())? {
            return Ok(build_result(
                req,
                full_body,
                included_sources,
                finished,
                outcome.as_ref(),
            ));
        }
        full_body.push_str(&finished.text);
    }

    if req.stream && !full_body.ends_with('\n') && !write_stream_bytes(out, b"\n")? {
        return Ok(build_result(
            req,
            full_body,
            included_sources,
            finished,
            outcome.as_ref(),
        ));
    }

    let result = build_result(req, full_body, included_sources, finished, outcome.as_ref());

    if req.stream {
        let footer = render_footer(&result.view);
        if write_stream_bytes(out, footer.as_bytes())? {
            let _ = flush_stream(out)?;
        }
    }

    Ok(result)
}

fn map_llm_error(err: LlmError) -> AnswerError {
    match err {
        LlmError::Ollama(e) => AnswerError::Ollama(e),
        LlmError::Claude(e) => AnswerError::Claude(e),
        LlmError::Output(e) => AnswerError::Io(e),
        LlmError::Unavailable(msg) => AnswerError::Unavailable(msg),
    }
}

fn abstain_without_llm(
    hits: &[SearchHit],
    req: &AnswerRequest<'_>,
    out: &mut dyn Write,
) -> Result<AnswerResult, AnswerError> {
    let sources = dedupe_closest_sources(hits.iter().map(|hit| hit_to_source(0, hit)));

    let view = AnswerView {
        question: req.question.to_owned(),
        mode: req.mode,
        body: ABSTAIN_SENTENCE.to_owned(),
        response_type: ResponseType::InsufficientDocumentation,
        sources,
        model: req.chat_model.to_owned(),
        inference: InferenceBackend::LocalOllama,
    };

    if req.stream {
        let header = render_header(req.mode);
        let footer = render_footer(&view);
        if write_stream_bytes(out, header.as_bytes())?
            && write_stream_bytes(out, ABSTAIN_SENTENCE.as_bytes())?
            && write_stream_bytes(out, b"\n")?
            && write_stream_bytes(out, footer.as_bytes())?
        {
            let _ = flush_stream(out)?;
        }
    }

    Ok(AnswerResult {
        view,
        llm_called: false,
        removed_citations: 0,
        removed_urls: 0,
        eval_count: None,
    })
}

fn build_result(
    req: &AnswerRequest<'_>,
    full_body: String,
    included_sources: Vec<SourceView>,
    finished: SanitizedAnswer,
    outcome: Option<&LlmOutcome>,
) -> AnswerResult {
    let trimmed_body = full_body.trim_end().to_owned();
    let (response_type, sources) = if is_abstention(&trimmed_body) {
        (
            ResponseType::InsufficientDocumentation,
            dedupe_closest_sources(included_sources),
        )
    } else {
        let selected = if finished.cited_ids.is_empty() {
            included_sources
        } else {
            included_sources
                .into_iter()
                .filter(|source| finished.cited_ids.contains(&source.id))
                .collect()
        };
        (ResponseType::DocumentationGrounded, selected)
    };

    let (inference, model) = match outcome {
        Some(o) => (o.backend, o.model.clone()),
        None => (InferenceBackend::LocalOllama, req.chat_model.to_owned()),
    };

    let view = AnswerView {
        question: req.question.to_owned(),
        mode: req.mode,
        body: trimmed_body,
        response_type,
        sources,
        model,
        inference,
    };

    AnswerResult {
        view,
        llm_called: true,
        removed_citations: finished.removed_citations,
        removed_urls: finished.removed_urls,
        eval_count: outcome.and_then(|o| o.eval_count),
    }
}

fn dedupe_closest_sources(sources: impl IntoIterator<Item = SourceView>) -> Vec<SourceView> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(CLOSEST_SECTIONS);
    for mut source in sources {
        if seen.insert((source.url.clone(), source.section_path.clone())) {
            source.id = rank_id(out.len());
            out.push(source);
            if out.len() == CLOSEST_SECTIONS {
                break;
            }
        }
    }
    out
}

fn rank_id(zero_based_idx: usize) -> u32 {
    u32::try_from(zero_based_idx.saturating_add(1)).unwrap_or(u32::MAX)
}

fn hit_to_source(id: u32, hit: &SearchHit) -> SourceView {
    SourceView {
        id,
        title: hit.title.clone(),
        section_path: hit.section_path.clone(),
        url: hit.url.clone(),
        score: hit.score,
    }
}

/// Writes bytes to `out`, returning `Ok(false)` when the downstream pipe has closed.
fn write_stream_bytes(out: &mut dyn Write, bytes: &[u8]) -> io::Result<bool> {
    match out.write_all(bytes) {
        Ok(()) => Ok(true),
        Err(err) if output::is_broken_pipe(&err) => Ok(false),
        Err(err) => Err(err),
    }
}

/// Flushes `out`, returning `Ok(false)` when the downstream pipe has closed.
fn flush_stream(out: &mut dyn Write) -> io::Result<bool> {
    match out.flush() {
        Ok(()) => Ok(true),
        Err(err) if output::is_broken_pipe(&err) => Ok(false),
        Err(err) => Err(err),
    }
}
