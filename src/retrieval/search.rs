//! Semantic search over stored chunk embeddings.

use std::collections::HashMap;

use rusqlite::Connection;

use crate::retrieval::cosine::{self, Candidate};
use crate::retrieval::embedder::{EmbedError, EmbeddingProvider};
use crate::storage::embeddings::{self, StoredVector};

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
