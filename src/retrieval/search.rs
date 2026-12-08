//! Semantic search over stored chunk embeddings.

use std::collections::HashMap;

use rusqlite::Connection;
use serde::Serialize;

use crate::retrieval::cosine::{self, Candidate};
use crate::retrieval::embedder::{EmbedError, EmbeddingProvider};
use crate::retrieval::fts;
use crate::storage::embeddings::{self, StoredVector};

/// Retrieval mechanism used to produce search hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalMode {
    Semantic,
    Fts5,
}

impl RetrievalMode {
    /// Returns the lowercase identifier used in JSON and status output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Fts5 => "fts5",
        }
    }
}

/// Ranked search result with the retrieval mode that found it.
#[derive(Debug, Clone, PartialEq)]
pub struct RetrievalOutcome {
    pub mode: RetrievalMode,
    pub hits: Vec<SearchHit>,
}

/// Abstracts chunk retrieval so `rag::answer` works with semantic embeddings or FTS5 fallback.
pub trait ChunkRetriever {
    fn retrieve(
        &self,
        conn: &Connection,
        query: &str,
        top_k: usize,
    ) -> Result<RetrievalOutcome, EmbedError>;
}

/// Semantic-only retriever wrapping an [`EmbeddingProvider`].
pub struct SemanticRetriever<'a>(pub &'a dyn EmbeddingProvider);

impl ChunkRetriever for SemanticRetriever<'_> {
    fn retrieve(
        &self,
        conn: &Connection,
        query: &str,
        top_k: usize,
    ) -> Result<RetrievalOutcome, EmbedError> {
        let hits = search_chunks(conn, self.0, query, top_k, None)?;
        Ok(RetrievalOutcome {
            mode: RetrievalMode::Semantic,
            hits,
        })
    }
}

/// Semantic retriever that falls back seamlessly to SQLite FTS5 when embeddings or Ollama are unavailable.
pub struct HybridFallbackRetriever<'a> {
    pub embedder: Option<&'a dyn EmbeddingProvider>,
    pub has_embeddings: bool,
    pub threshold: Option<f64>,
    pub allow_single_term_or: bool,
}

impl ChunkRetriever for HybridFallbackRetriever<'_> {
    fn retrieve(
        &self,
        conn: &Connection,
        query: &str,
        top_k: usize,
    ) -> Result<RetrievalOutcome, EmbedError> {
        if self.has_embeddings
            && let Some(embedder) = self.embedder
        {
            match search_chunks(conn, embedder, query, top_k, self.threshold) {
                Ok(hits) => {
                    return Ok(RetrievalOutcome {
                        mode: RetrievalMode::Semantic,
                        hits,
                    });
                }
                Err(EmbedError::Ollama(err)) => {
                    tracing::debug!(
                        error = %err,
                        "Ollama embedding unavailable during search; falling back to SQLite FTS5"
                    );
                }
                Err(err) => return Err(err),
            }
        }

        let hits = fts::search_fts(
            conn,
            query,
            top_k,
            self.threshold,
            self.allow_single_term_or,
        )?;
        Ok(RetrievalOutcome {
            mode: RetrievalMode::Fts5,
            hits,
        })
    }
}

/// Ranked semantic search result returned by [`search_chunks`].
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub rank: usize,
    pub score: f64,
    pub chunk_id: i64,
    pub document_id: i64,
    pub stable_chunk_id: String,
    pub title: String,
    pub section_path: String,
    pub url: String,
    pub content: String,
}

/// Embeds `query` and ranks stored active vectors for `provider.model_name()` by cosine similarity.
pub fn search_chunks(
    conn: &Connection,
    provider: &dyn EmbeddingProvider,
    query: &str,
    top_k: usize,
    threshold: Option<f64>,
) -> Result<Vec<SearchHit>, EmbedError> {
    let query_vec = provider.embed_query(query)?;
    let stored = embeddings::load_vectors(conn, provider.model_name())?;
    if stored.is_empty() || top_k == 0 {
        return Ok(Vec::new());
    }

    let ranked_pairs: Vec<(usize, f64)> = {
        let mut idx_by_id: HashMap<&str, usize> = HashMap::with_capacity(stored.len());
        let mut candidates: Vec<Candidate<'_>> = Vec::with_capacity(stored.len());
        for (idx, item) in stored.iter().enumerate() {
            idx_by_id.insert(item.stable_chunk_id.as_str(), idx);
            candidates.push(Candidate {
                stable_chunk_id: item.stable_chunk_id.as_str(),
                vector: item.vector.as_slice(),
            });
        }

        let ranked = cosine::rank(&query_vec, candidates, top_k, threshold);
        ranked
            .iter()
            .filter_map(|scored| {
                idx_by_id
                    .get(scored.stable_chunk_id.as_str())
                    .map(|&idx| (idx, scored.score))
            })
            .collect()
    };

    let mut slots: Vec<Option<StoredVector>> = stored.into_iter().map(Some).collect();
    let mut hits = Vec::with_capacity(ranked_pairs.len());
    for (pos, (idx, score)) in ranked_pairs.into_iter().enumerate() {
        if let Some(item) = slots[idx].take() {
            hits.push(SearchHit {
                rank: pos + 1,
                score,
                chunk_id: item.chunk_id,
                document_id: item.document_id,
                stable_chunk_id: item.stable_chunk_id,
                title: item.title,
                section_path: item.section_path,
                url: item.url,
                content: item.content,
            });
        }
    }

    Ok(hits)
}
