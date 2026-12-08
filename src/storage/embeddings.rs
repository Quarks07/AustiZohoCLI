//! Embedding persistence, coverage queries, and vector loading.

use std::collections::BTreeSet;

use rusqlite::{Connection, params};

use crate::retrieval::codec::{self, VECTOR_FORMAT};
use crate::storage::{StorageError, with_tx};

/// Active document chunk missing a current embedding for the target model/digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingChunk {
    pub chunk_id: i64,
    pub stable_chunk_id: String,
    pub chunk_hash: String,
    pub section_path: String,
    pub content: String,
}

/// Embedding vector record to insert or update in `chunk_embeddings`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmbeddingRow<'a> {
    pub chunk_id: i64,
    pub stable_chunk_id: &'a str,
    pub chunk_hash: &'a str,
    pub model_name: &'a str,
    pub model_digest: Option<&'a str>,
    pub vector: &'a [f32],
}

/// Embedding coverage summary over currently `ACTIVE` chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coverage {
    pub active_chunks: u64,
    pub current: u64,
    pub dimensions: Vec<u32>,
}

/// Decoded active chunk vector joined with document metadata for similarity ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredVector {
    pub chunk_id: i64,
    pub document_id: i64,
    pub stable_chunk_id: String,
    pub title: String,
    pub section_path: String,
    pub url: String,
    pub content: String,
    pub vector: Vec<f32>,
}

fn to_u64(val: i64, what: &str) -> Result<u64, StorageError> {
    u64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` cannot convert to u64"),
    })
}

fn to_u32(val: i64, what: &str) -> Result<u32, StorageError> {
    u32::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` cannot convert to u32"),
    })
}

fn to_i64(val: usize, what: &str) -> Result<i64, StorageError> {
    i64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` overflows SQLite INTEGER"),
    })
}

/// Returns active chunks needing embeddings for `(model_name, model_digest)`, ordered by `chunk_id`.
pub fn pending_chunks(
    conn: &Connection,
    model_name: &str,
    model_digest: Option<&str>,
    force: bool,
) -> Result<Vec<PendingChunk>, StorageError> {
    let mut out = Vec::new();
    if force {
        let mut stmt = conn.prepare(
            "SELECT id, stable_chunk_id, chunk_hash, section_path, content
             FROM active_document_chunks
             ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            out.push(PendingChunk {
                chunk_id: row.get(0)?,
                stable_chunk_id: row.get(1)?,
                chunk_hash: row.get(2)?,
                section_path: row.get(3)?,
                content: row.get(4)?,
            });
        }
        return Ok(out);
    }

    let mut stmt = conn.prepare(
        "SELECT c.id, c.stable_chunk_id, c.chunk_hash, c.section_path, c.content
         FROM active_document_chunks c
         LEFT JOIN chunk_embeddings e
           ON e.document_chunk_id = c.id
          AND e.model_name = ?1
         WHERE e.id IS NULL
            OR e.stable_chunk_id != c.stable_chunk_id
            OR e.chunk_hash != c.chunk_hash
            OR (?2 IS NOT NULL AND (e.model_digest IS NULL OR e.model_digest != ?2))
         ORDER BY c.id ASC",
    )?;
    let mut rows = stmt.query(params![model_name, model_digest])?;
    while let Some(row) = rows.next()? {
        out.push(PendingChunk {
            chunk_id: row.get(0)?,
            stable_chunk_id: row.get(1)?,
            chunk_hash: row.get(2)?,
            section_path: row.get(3)?,
            content: row.get(4)?,
        });
    }
    Ok(out)
}

/// Inserts or updates a batch of embedding vectors in a single transaction.
pub fn upsert_embeddings(
    conn: &Connection,
    rows: &[EmbeddingRow<'_>],
) -> Result<usize, StorageError> {
    for row in rows {
        if row.vector.is_empty() {
            return Err(StorageError::InvalidStatus {
                reason: format!(
                    "embedding vector for chunk {} must not be empty",
                    row.chunk_id
                ),
            });
        }
    }

    if rows.is_empty() {
        return Ok(0);
    }

    with_tx(conn, |tx| {
        let mut stmt = tx.prepare(
            "INSERT INTO chunk_embeddings (
               document_chunk_id, stable_chunk_id, model_name, model_digest,
               dimensions, vector_format, vector_data, chunk_hash,
               created_at, updated_at
             ) VALUES (
               ?1, ?2, ?3, ?4,
               ?5, ?6, ?7, ?8,
               strftime('%Y-%m-%dT%H:%M:%SZ','now'),
               strftime('%Y-%m-%dT%H:%M:%SZ','now')
             )
             ON CONFLICT(document_chunk_id, model_name) DO UPDATE SET
               stable_chunk_id = excluded.stable_chunk_id,
               model_digest = excluded.model_digest,
               dimensions = excluded.dimensions,
               vector_format = excluded.vector_format,
               vector_data = excluded.vector_data,
               chunk_hash = excluded.chunk_hash,
               updated_at = excluded.updated_at",
        )?;

        for row in rows {
            let dims = to_i64(row.vector.len(), "dimensions")?;
            let encoded = codec::encode_f32le(row.vector);
            stmt.execute(params![
                row.chunk_id,
                row.stable_chunk_id,
                row.model_name,
                row.model_digest,
                dims,
                VECTOR_FORMAT,
                encoded,
                row.chunk_hash,
            ])?;
        }
        Ok(rows.len())
    })
}

/// Computes embedding coverage and distinct vector dimensions across active chunks.
pub fn coverage(
    conn: &Connection,
    model_name: &str,
    model_digest: Option<&str>,
) -> Result<Coverage, StorageError> {
    let active_raw: i64 =
        conn.query_row("SELECT COUNT(*) FROM active_document_chunks", [], |row| {
            row.get(0)
        })?;
    let active_chunks = to_u64(active_raw, "active_chunks")?;

    let mut stmt = conn.prepare(
        "SELECT COUNT(*), e.dimensions
         FROM active_document_chunks c
         JOIN chunk_embeddings e
           ON e.document_chunk_id = c.id
          AND e.model_name = ?1
         WHERE e.stable_chunk_id = c.stable_chunk_id
           AND e.chunk_hash = c.chunk_hash
           AND (?2 IS NULL OR e.model_digest = ?2)
           AND e.vector_format = 'f32le'
           AND e.dimensions > 0
           AND length(e.vector_data) = e.dimensions * 4
         GROUP BY e.dimensions
         ORDER BY e.dimensions ASC",
    )?;
    let mut rows = stmt.query(params![model_name, model_digest])?;

    let mut current: u64 = 0;
    let mut dims = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let count_raw: i64 = row.get(0)?;
        let dim_raw: i64 = row.get(1)?;
        current = current.saturating_add(to_u64(count_raw, "current embedding count")?);
        dims.insert(to_u32(dim_raw, "dimensions")?);
    }

    Ok(Coverage {
        active_chunks,
        current,
        dimensions: dims.into_iter().collect(),
    })
}

/// Loads all valid active chunk vectors for `model_name` in one joined SQL query.
pub fn load_vectors(
    conn: &Connection,
    model_name: &str,
) -> Result<Vec<StoredVector>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT c.id, c.document_id, c.stable_chunk_id, d.title, c.section_path,
                d.canonical_url, c.content, e.dimensions, e.vector_data
         FROM chunk_embeddings e
         JOIN document_chunks c ON c.id = e.document_chunk_id
         JOIN documents d ON d.id = c.document_id
         WHERE d.status = 'ACTIVE'
           AND e.model_name = ?1
           AND e.stable_chunk_id = c.stable_chunk_id
           AND e.chunk_hash = c.chunk_hash
           AND e.vector_format = 'f32le'
           AND e.dimensions > 0
           AND length(e.vector_data) = e.dimensions * 4
         ORDER BY c.id ASC",
    )?;
    let mut rows = stmt.query(params![model_name])?;

    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let chunk_id: i64 = row.get(0)?;
        let document_id: i64 = row.get(1)?;
        let stable_chunk_id: String = row.get(2)?;
        let title: String = row.get(3)?;
        let section_path: String = row.get(4)?;
        let url: String = row.get(5)?;
        let content: String = row.get(6)?;
        let dims_raw: i64 = row.get(7)?;
        let vector_data: Vec<u8> = row.get(8)?;

        let Ok(dims) = usize::try_from(dims_raw) else {
            tracing::warn!(
                chunk_id,
                stable_chunk_id = %stable_chunk_id,
                dimensions = dims_raw,
                "skipping stored embedding with invalid dimensions"
            );
            continue;
        };

        let vector = match codec::decode_f32le(&vector_data, dims) {
            Ok(vec) => vec,
            Err(err) => {
                tracing::warn!(
                    chunk_id,
                    stable_chunk_id = %stable_chunk_id,
                    error = %err,
                    "skipping unreadable stored embedding vector"
                );
                continue;
            }
        };

        out.push(StoredVector {
            chunk_id,
            document_id,
            stable_chunk_id,
            title,
            section_path,
            url,
            content,
            vector,
        });
    }

    Ok(out)
}
