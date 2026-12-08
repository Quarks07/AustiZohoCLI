//! Batch embedding orchestrator over pending active document chunks.

use std::time::Instant;

use rusqlite::Connection;

use crate::crawler::chunk::embedding_input;
use crate::ollama::OllamaError;
use crate::retrieval::embedder::{
    DOCUMENT_PREFIX, EmbedError, EmbeddingProvider, MAX_EMBED_INPUT_CHARS,
};
use crate::storage::embeddings::{self, EmbeddingRow, PendingChunk};

/// Options controlling batch indexing behavior.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexOptions {
    pub batch_size: usize,
    pub force: bool,
    pub dry_run: bool,
}

impl Default for IndexOptions {
    fn default() -> Self {
        Self {
            batch_size: 16,
            force: false,
            dry_run: false,
        }
    }
}

/// Summary report returned by [`index_chunks`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexReport {
    pub model: String,
    pub model_digest: Option<String>,
    pub active_chunks: u64,
    pub pending: u64,
    pub embedded: u64,
    pub skipped: u64,
    pub failed: u64,
    pub coverage_current: u64,
    pub dimensions: Vec<u32>,
    pub dry_run: bool,
    pub elapsed_ms: u128,
}

/// Generates and persists embeddings for pending active chunks in batches.
pub fn index_chunks(
    conn: &Connection,
    provider: &dyn EmbeddingProvider,
    model_digest: Option<&str>,
    opts: &IndexOptions,
    progress: &mut dyn FnMut(u64 /*done*/, u64 /*total*/),
) -> Result<IndexReport, EmbedError> {
    let started = Instant::now();
    let model = provider.model_name();

    let cov_before = embeddings::coverage(conn, model, model_digest)?;
    let pending = embeddings::pending_chunks(conn, model, model_digest, opts.force)?;
    let pending_count = u64::try_from(pending.len()).unwrap_or(u64::MAX);
    let skipped = cov_before.active_chunks.saturating_sub(pending_count);

    if opts.dry_run {
        return Ok(IndexReport {
            model: model.to_owned(),
            model_digest: model_digest.map(str::to_owned),
            active_chunks: cov_before.active_chunks,
            pending: pending_count,
            embedded: 0,
            skipped,
            failed: 0,
            coverage_current: cov_before.current,
            dimensions: cov_before.dimensions,
            dry_run: true,
            elapsed_ms: started.elapsed().as_millis(),
        });
    }

    let batch_size = opts.batch_size.max(1);
    let mut embedded: u64 = 0;
    let mut failed: u64 = 0;
    let mut done: u64 = 0;

    for chunk_batch in pending.chunks(batch_size) {
        let mut valid: Vec<(&PendingChunk, String)> = Vec::with_capacity(chunk_batch.len());

        for chunk in chunk_batch {
            let text = embedding_input(&chunk.section_path, &chunk.content);
            if let Some(reason) = preflight_reject_reason(&text) {
                tracing::warn!(
                    chunk_id = chunk.chunk_id,
                    stable_chunk_id = %chunk.stable_chunk_id,
                    reason,
                    "skipping chunk that fails embedding input validation"
                );
                failed = failed.saturating_add(1);
                continue;
            }
            valid.push((chunk, text));
        }

        if !valid.is_empty() {
            let texts: Vec<String> = valid.iter().map(|(_, text)| text.clone()).collect();
            match provider.embed_documents(&texts) {
                Ok(vectors) => {
                    if vectors.len() != valid.len() || vectors.iter().any(Vec::is_empty) {
                        tracing::warn!(
                            expected = valid.len(),
                            returned = vectors.len(),
                            "embedding provider returned mismatched or empty batch; marking batch failed"
                        );
                        failed = failed.saturating_add(valid.len() as u64);
                    } else {
                        let rows: Vec<EmbeddingRow<'_>> = valid
                            .iter()
                            .zip(vectors.iter())
                            .map(|((chunk, _), vector)| EmbeddingRow {
                                chunk_id: chunk.chunk_id,
                                stable_chunk_id: &chunk.stable_chunk_id,
                                chunk_hash: &chunk.chunk_hash,
                                model_name: model,
                                model_digest,
                                vector: vector.as_slice(),
                            })
                            .collect();
                        let written = embeddings::upsert_embeddings(conn, &rows)?;
                        embedded = embedded.saturating_add(written as u64);
                    }
                }
                Err(err @ EmbedError::Ollama(OllamaError::Unreachable(_))) => {
                    return Err(err);
                }
                Err(err) => {
                    tracing::warn!(
                        batch_size = valid.len(),
                        error = %err,
                        "embedding batch failed; skipping batch"
                    );
                    failed = failed.saturating_add(valid.len() as u64);
                }
            }
        }

        done = done.saturating_add(chunk_batch.len() as u64);
        progress(done, pending_count);
    }

    let cov_after = embeddings::coverage(conn, model, model_digest)?;

    Ok(IndexReport {
        model: model.to_owned(),
        model_digest: model_digest.map(str::to_owned),
        active_chunks: cov_after.active_chunks,
        pending: pending_count,
        embedded,
        skipped,
        failed,
        coverage_current: cov_after.current,
        dimensions: cov_after.dimensions,
        dry_run: false,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

fn preflight_reject_reason(text: &str) -> Option<&'static str> {
    let body = text.strip_prefix(DOCUMENT_PREFIX).unwrap_or(text);
    if body.trim().is_empty() {
        return Some("empty input");
    }
    let formatted_chars = if text.starts_with(DOCUMENT_PREFIX) {
        text.chars().count()
    } else {
        DOCUMENT_PREFIX.chars().count() + text.chars().count()
    };
    if formatted_chars > MAX_EMBED_INPUT_CHARS {
        return Some("input exceeds 2400 char limit");
    }
    None
}
