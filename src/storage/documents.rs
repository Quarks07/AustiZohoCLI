//! Document, chunk, alias, and outgoing-link repository operations.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, params};

use crate::storage::{StorageError, with_tx};

/// Lifecycle state of a stored documentation page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentStatus {
    Active,
    Missing,
    Disallowed,
}

impl DocumentStatus {
    /// Returns the SQL string representation for this status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Missing => "MISSING",
            Self::Disallowed => "DISALLOWED",
        }
    }
}

impl fmt::Display for DocumentStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DocumentStatus {
    type Err = StorageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "ACTIVE" => Ok(Self::Active),
            "MISSING" => Ok(Self::Missing),
            "DISALLOWED" => Ok(Self::Disallowed),
            other => Err(StorageError::InvalidStatus {
                reason: format!("unknown document status `{other}`"),
            }),
        }
    }
}

/// Reason a document is in `MISSING` or `DISALLOWED` status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusReason {
    Robots,
    Noindex,
    Http404,
    Http410,
}

impl StatusReason {
    /// Returns the SQL string representation for this status reason.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Robots => "robots",
            Self::Noindex => "noindex",
            Self::Http404 => "http_404",
            Self::Http410 => "http_410",
        }
    }
}

impl fmt::Display for StatusReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StatusReason {
    type Err = StorageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "robots" => Ok(Self::Robots),
            "noindex" => Ok(Self::Noindex),
            "http_404" => Ok(Self::Http404),
            "http_410" => Ok(Self::Http410),
            other => Err(StorageError::InvalidStatus {
                reason: format!("unknown status reason `{other}`"),
            }),
        }
    }
}

/// Kind of URL alias mapping to a canonical document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasKind {
    Normalized,
    Redirect,
    Canonical,
}

impl AliasKind {
    /// Returns the SQL string representation for this alias kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normalized => "normalized",
            Self::Redirect => "redirect",
            Self::Canonical => "canonical",
        }
    }
}

impl fmt::Display for AliasKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AliasKind {
    type Err = StorageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "normalized" => Ok(Self::Normalized),
            "redirect" => Ok(Self::Redirect),
            "canonical" => Ok(Self::Canonical),
            other => Err(StorageError::InvalidStatus {
                reason: format!("unknown alias kind `{other}`"),
            }),
        }
    }
}

/// Extracted page fields passed to [`upsert_page`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRecord<'a> {
    pub canonical_url: &'a str,
    pub title: &'a str,
    pub description: Option<&'a str>,
    pub breadcrumbs: Option<&'a str>,
    pub clean_text: &'a str,
    pub raw_sha256: &'a str,
    pub clean_sha256: &'a str,
    pub http_status: u16,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
}

/// Result of [`upsert_page`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpsertOutcome {
    Inserted { id: i64 },
    Updated { id: i64 },
    Unchanged { id: i64 },
}

/// Chunk fields passed to [`replace_chunks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRecord<'a> {
    pub index: u32,
    pub heading: Option<&'a str>,
    pub section_path: &'a str,
    pub content: &'a str,
    pub char_count: u32,
    pub token_estimate: u32,
    pub chunk_hash: &'a str,
    pub stable_chunk_id: &'a str,
}

/// Counts of kept, inserted, and deleted chunks from [`replace_chunks`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkReplaceStats {
    pub kept: usize,
    pub inserted: usize,
    pub deleted: usize,
}

/// Summary row returned by [`list_documents`] and embedded in [`DocumentDetail`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSummary {
    pub id: i64,
    pub title: String,
    pub canonical_url: String,
    pub status: DocumentStatus,
    pub status_reason: Option<StatusReason>,
    pub chunk_count: u32,
    pub last_fetched_at: String,
}

/// Summary of one chunk in [`DocumentDetail`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSummary {
    pub index: u32,
    pub section_path: String,
    pub char_count: u32,
    pub stable_chunk_id: String,
}

/// Full document view returned by [`get_document`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentDetail {
    pub summary: DocumentSummary,
    pub description: Option<String>,
    pub breadcrumbs: Option<String>,
    pub char_count: u32,
    pub clean_text: String,
    pub http_status: u16,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub first_seen_at: String,
    pub last_changed_at: String,
    pub chunks: Vec<ChunkSummary>,
}

/// Corpus counts across document statuses and active chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatusCounts {
    pub active: u64,
    pub missing: u64,
    pub disallowed: u64,
    pub active_chunks: u64,
}

fn to_i64(val: usize, what: &str) -> Result<i64, StorageError> {
    i64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` overflows SQLite INTEGER"),
    })
}

fn to_u32(val: i64, what: &str) -> Result<u32, StorageError> {
    u32::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` cannot convert to u32"),
    })
}

fn to_u64(val: i64, what: &str) -> Result<u64, StorageError> {
    u64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` cannot convert to u64"),
    })
}

fn to_u16(val: i64, what: &str) -> Result<u16, StorageError> {
    u16::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{what} value `{val}` cannot convert to u16"),
    })
}

fn ensure_document_exists(conn: &Connection, document_id: i64) -> Result<(), StorageError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM documents WHERE id = ?1",
            params![document_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(StorageError::NotFound {
            what: "document",
            id: document_id,
        });
    }
    Ok(())
}

/// Inserts a new document or updates an existing one based on status and `clean_sha256`.
pub fn upsert_page(
    conn: &Connection,
    page: &PageRecord<'_>,
    run_id: i64,
) -> Result<UpsertOutcome, StorageError> {
    let char_count = to_i64(page.clean_text.chars().count(), "char_count")?;
    let http_status = i64::from(page.http_status);

    with_tx(conn, |tx| {
        let existing: Option<(i64, String, String)> = tx
            .query_row(
                "SELECT id, status, clean_sha256 FROM documents WHERE canonical_url = ?1",
                params![page.canonical_url],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        match existing {
            None => {
                tx.execute(
                    "INSERT INTO documents (
                       canonical_url, title, description, breadcrumbs, clean_text,
                       raw_sha256, clean_sha256, char_count, chunk_count, http_status,
                       etag, last_modified, status, status_reason,
                       first_seen_at, last_fetched_at, last_changed_at,
                       last_crawl_run_id, last_seen_run_id
                     ) VALUES (
                       ?1, ?2, ?3, ?4, ?5,
                       ?6, ?7, ?8, 0, ?9,
                       ?10, ?11, 'ACTIVE', NULL,
                       strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                       strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                       strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                       ?12, ?12
                     )",
                    params![
                        page.canonical_url,
                        page.title,
                        page.description,
                        page.breadcrumbs,
                        page.clean_text,
                        page.raw_sha256,
                        page.clean_sha256,
                        char_count,
                        http_status,
                        page.etag,
                        page.last_modified,
                        run_id,
                    ],
                )?;
                Ok(UpsertOutcome::Inserted {
                    id: tx.last_insert_rowid(),
                })
            }
            Some((id, status, existing_clean_sha256)) => {
                if status == DocumentStatus::Active.as_str()
                    && existing_clean_sha256 == page.clean_sha256
                {
                    tx.execute(
                        "UPDATE documents
                         SET last_fetched_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                             last_seen_run_id = ?1,
                             last_crawl_run_id = ?1,
                             etag = ?2,
                             last_modified = ?3,
                             raw_sha256 = ?4,
                             http_status = ?5
                         WHERE id = ?6",
                        params![
                            run_id,
                            page.etag,
                            page.last_modified,
                            page.raw_sha256,
                            http_status,
                            id,
                        ],
                    )?;
                    Ok(UpsertOutcome::Unchanged { id })
                } else {
                    tx.execute(
                        "UPDATE documents
                         SET title = ?1,
                             description = ?2,
                             breadcrumbs = ?3,
                             clean_text = ?4,
                             raw_sha256 = ?5,
                             clean_sha256 = ?6,
                             char_count = ?7,
                             http_status = ?8,
                             etag = ?9,
                             last_modified = ?10,
                             status = 'ACTIVE',
                             status_reason = NULL,
                             last_fetched_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                             last_changed_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                             last_crawl_run_id = ?11,
                             last_seen_run_id = ?11
                         WHERE id = ?12",
                        params![
                            page.title,
                            page.description,
                            page.breadcrumbs,
                            page.clean_text,
                            page.raw_sha256,
                            page.clean_sha256,
                            char_count,
                            http_status,
                            page.etag,
                            page.last_modified,
                            run_id,
                            id,
                        ],
                    )?;
                    Ok(UpsertOutcome::Updated { id })
                }
            }
        }
    })
}

/// Replaces chunks for `document_id`, preserving row IDs (and embeddings) for unchanged `stable_chunk_id`s.
pub fn replace_chunks(
    conn: &Connection,
    document_id: i64,
    chunks: &[ChunkRecord<'_>],
) -> Result<ChunkReplaceStats, StorageError> {
    let mut by_stable_id = HashMap::with_capacity(chunks.len());
    for chunk in chunks {
        if by_stable_id.insert(chunk.stable_chunk_id, chunk).is_some() {
            return Err(StorageError::DuplicateChunkId {
                stable_chunk_id: chunk.stable_chunk_id.to_string(),
            });
        }
    }

    let chunk_count = to_i64(chunks.len(), "chunk_count")?;

    with_tx(conn, |tx| {
        ensure_document_exists(tx, document_id)?;

        let existing_rows = {
            let mut stmt = tx.prepare(
                "SELECT id, stable_chunk_id FROM document_chunks WHERE document_id = ?1",
            )?;
            let mapped = stmt.query_map(params![document_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        };

        let mut kept_ids = HashSet::new();
        let mut to_keep = Vec::new();
        let mut to_delete = Vec::new();

        for (row_id, stable_id) in existing_rows {
            if let Some(chunk) = by_stable_id.get(stable_id.as_str()) {
                kept_ids.insert(stable_id);
                to_keep.push((row_id, *chunk));
            } else {
                to_delete.push(row_id);
            }
        }

        let deleted = to_delete.len();
        for row_id in to_delete {
            tx.execute("DELETE FROM document_chunks WHERE id = ?1", params![row_id])?;
        }

        let kept = to_keep.len();
        for (row_id, chunk) in to_keep {
            tx.execute(
                "UPDATE document_chunks
                 SET chunk_index = ?1,
                     heading = ?2,
                     section_path = ?3,
                     updated_at = strftime('%Y-%m-%dT%H:%M:%SZ','now')
                 WHERE id = ?4",
                params![
                    i64::from(chunk.index),
                    chunk.heading,
                    chunk.section_path,
                    row_id,
                ],
            )?;
        }

        let mut inserted = 0usize;
        for chunk in chunks {
            if kept_ids.contains(chunk.stable_chunk_id) {
                continue;
            }
            tx.execute(
                "INSERT INTO document_chunks (
                   document_id, chunk_index, heading, section_path, content,
                   char_count, token_estimate, chunk_hash, stable_chunk_id,
                   created_at, updated_at
                 ) VALUES (
                   ?1, ?2, ?3, ?4, ?5,
                   ?6, ?7, ?8, ?9,
                   strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                   strftime('%Y-%m-%dT%H:%M:%SZ','now')
                 )",
                params![
                    document_id,
                    i64::from(chunk.index),
                    chunk.heading,
                    chunk.section_path,
                    chunk.content,
                    i64::from(chunk.char_count),
                    i64::from(chunk.token_estimate),
                    chunk.chunk_hash,
                    chunk.stable_chunk_id,
                ],
            )?;
            inserted += 1;
        }

        tx.execute(
            "UPDATE documents SET chunk_count = ?1 WHERE id = ?2",
            params![chunk_count, document_id],
        )?;

        Ok(ChunkReplaceStats {
            kept,
            inserted,
            deleted,
        })
    })
}

/// Records an HTTP 304 Not Modified response without changing content or `last_changed_at`.
pub fn mark_not_modified(
    conn: &Connection,
    document_id: i64,
    run_id: i64,
) -> Result<(), StorageError> {
    with_tx(conn, |tx| {
        let changed = tx.execute(
            "UPDATE documents
             SET last_fetched_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                 last_seen_run_id = ?1
             WHERE id = ?2",
            params![run_id, document_id],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                what: "document",
                id: document_id,
            });
        }
        Ok(())
    })
}

/// Updates `last_seen_run_id` only.
pub fn mark_seen(conn: &Connection, document_id: i64, run_id: i64) -> Result<(), StorageError> {
    with_tx(conn, |tx| {
        let changed = tx.execute(
            "UPDATE documents SET last_seen_run_id = ?1 WHERE id = ?2",
            params![run_id, document_id],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                what: "document",
                id: document_id,
            });
        }
        Ok(())
    })
}

/// Sets document lifecycle status and reason, enforcing the ACTIVE/reason invariant.
pub fn set_status(
    conn: &Connection,
    document_id: i64,
    status: DocumentStatus,
    reason: Option<StatusReason>,
    run_id: i64,
) -> Result<(), StorageError> {
    match (status, reason) {
        (DocumentStatus::Active, None) => {}
        (DocumentStatus::Missing | DocumentStatus::Disallowed, Some(_)) => {}
        _ => {
            return Err(StorageError::InvalidStatus {
                reason: format!(
                    "status `{}` is invalid with reason `{:?}`",
                    status.as_str(),
                    reason.map(StatusReason::as_str)
                ),
            });
        }
    }

    with_tx(conn, |tx| {
        let changed = tx.execute(
            "UPDATE documents
             SET status = ?1,
                 status_reason = ?2,
                 last_crawl_run_id = ?3
             WHERE id = ?4",
            params![
                status.as_str(),
                reason.map(StatusReason::as_str),
                run_id,
                document_id,
            ],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                what: "document",
                id: document_id,
            });
        }
        Ok(())
    })
}

/// Finds a document ID by `canonical_url` first, then by `document_url_aliases.url`.
pub fn find_document_id(conn: &Connection, url: &str) -> Result<Option<i64>, StorageError> {
    let direct: Option<i64> = conn
        .query_row(
            "SELECT id FROM documents WHERE canonical_url = ?1",
            params![url],
            |row| row.get(0),
        )
        .optional()?;
    if direct.is_some() {
        return Ok(direct);
    }

    let aliased: Option<i64> = conn
        .query_row(
            "SELECT document_id FROM document_url_aliases WHERE url = ?1",
            params![url],
            |row| row.get(0),
        )
        .optional()?;
    Ok(aliased)
}

/// Inserts or repoints an alias URL to `document_id`, skipping when it matches `canonical_url`.
pub fn add_alias(
    conn: &Connection,
    url: &str,
    document_id: i64,
    kind: AliasKind,
) -> Result<(), StorageError> {
    with_tx(conn, |tx| {
        let canonical_url: Option<String> = tx
            .query_row(
                "SELECT canonical_url FROM documents WHERE id = ?1",
                params![document_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(canonical_url) = canonical_url else {
            return Err(StorageError::NotFound {
                what: "document",
                id: document_id,
            });
        };

        if canonical_url == url {
            return Ok(());
        }

        tx.execute(
            "INSERT INTO document_url_aliases (url, document_id, kind, created_at)
             VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ','now'))
             ON CONFLICT(url) DO UPDATE SET
               document_id = excluded.document_id,
               kind = excluded.kind,
               created_at = excluded.created_at",
            params![url, document_id, kind.as_str()],
        )?;
        Ok(())
    })
}

/// Replaces the outgoing in-scope link set for `document_id`, deduplicating targets.
pub fn replace_links(
    conn: &Connection,
    document_id: i64,
    targets: &[String],
) -> Result<(), StorageError> {
    let unique_targets: BTreeSet<&str> = targets.iter().map(String::as_str).collect();

    with_tx(conn, |tx| {
        ensure_document_exists(tx, document_id)?;
        tx.execute(
            "DELETE FROM document_links WHERE document_id = ?1",
            params![document_id],
        )?;
        for target in unique_targets {
            tx.execute(
                "INSERT INTO document_links (document_id, target_url) VALUES (?1, ?2)",
                params![document_id, target],
            )?;
        }
        Ok(())
    })
}

/// Returns outgoing link URLs for `document_id` sorted lexicographically.
pub fn links_of(conn: &Connection, document_id: i64) -> Result<Vec<String>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT target_url FROM document_links WHERE document_id = ?1 ORDER BY target_url ASC",
    )?;
    let rows = stmt.query_map(params![document_id], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Returns `(etag, last_modified)` validators for `document_id`.
pub fn validators(
    conn: &Connection,
    document_id: i64,
) -> Result<(Option<String>, Option<String>), StorageError> {
    let result: Option<(Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT etag, last_modified FROM documents WHERE id = ?1",
            params![document_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    result.ok_or(StorageError::NotFound {
        what: "document",
        id: document_id,
    })
}

fn map_document_summary(row: &rusqlite::Row<'_>) -> Result<DocumentSummary, StorageError> {
    let id: i64 = row.get(0)?;
    let title: String = row.get(1)?;
    let canonical_url: String = row.get(2)?;
    let status_raw: String = row.get(3)?;
    let reason_raw: Option<String> = row.get(4)?;
    let chunk_count_raw: i64 = row.get(5)?;
    let last_fetched_at: String = row.get(6)?;

    let status = DocumentStatus::from_str(&status_raw)?;
    let status_reason = reason_raw
        .as_deref()
        .map(StatusReason::from_str)
        .transpose()?;
    let chunk_count = to_u32(chunk_count_raw, "chunk_count")?;

    Ok(DocumentSummary {
        id,
        title,
        canonical_url,
        status,
        status_reason,
        chunk_count,
        last_fetched_at,
    })
}

/// Lists documents ordered by `id`, optionally filtered by `status`, up to `limit`.
pub fn list_documents(
    conn: &Connection,
    status: Option<DocumentStatus>,
    limit: u32,
) -> Result<Vec<DocumentSummary>, StorageError> {
    let limit_i64 = i64::from(limit);
    let mut out = Vec::new();

    match status {
        Some(filter) => {
            let mut stmt = conn.prepare(
                "SELECT id, title, canonical_url, status, status_reason, chunk_count, last_fetched_at
                 FROM documents
                 WHERE status = ?1
                 ORDER BY id ASC
                 LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![filter.as_str(), limit_i64])?;
            while let Some(row) = rows.next()? {
                out.push(map_document_summary(row)?);
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT id, title, canonical_url, status, status_reason, chunk_count, last_fetched_at
                 FROM documents
                 ORDER BY id ASC
                 LIMIT ?1",
            )?;
            let mut rows = stmt.query(params![limit_i64])?;
            while let Some(row) = rows.next()? {
                out.push(map_document_summary(row)?);
            }
        }
    }

    Ok(out)
}

/// Fetches full metadata and chunk summaries for `id`, or `None` if absent.
pub fn get_document(conn: &Connection, id: i64) -> Result<Option<DocumentDetail>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, title, canonical_url, status, status_reason, chunk_count, last_fetched_at,
                description, breadcrumbs, char_count, clean_text, http_status,
                etag, last_modified, first_seen_at, last_changed_at
         FROM documents
         WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };

    let summary = map_document_summary(row)?;
    let description: Option<String> = row.get(7)?;
    let breadcrumbs: Option<String> = row.get(8)?;
    let char_count_raw: i64 = row.get(9)?;
    let clean_text: String = row.get(10)?;
    let http_status_raw: i64 = row.get(11)?;
    let etag: Option<String> = row.get(12)?;
    let last_modified: Option<String> = row.get(13)?;
    let first_seen_at: String = row.get(14)?;
    let last_changed_at: String = row.get(15)?;

    let char_count = to_u32(char_count_raw, "char_count")?;
    let http_status = to_u16(http_status_raw, "http_status")?;

    drop(rows);
    drop(stmt);

    let mut chunk_stmt = conn.prepare(
        "SELECT chunk_index, section_path, char_count, stable_chunk_id
         FROM document_chunks
         WHERE document_id = ?1
         ORDER BY chunk_index ASC",
    )?;
    let mut chunk_rows = chunk_stmt.query(params![id])?;
    let mut chunks = Vec::new();
    while let Some(crow) = chunk_rows.next()? {
        let index_raw: i64 = crow.get(0)?;
        let section_path: String = crow.get(1)?;
        let chunk_chars_raw: i64 = crow.get(2)?;
        let stable_chunk_id: String = crow.get(3)?;
        chunks.push(ChunkSummary {
            index: to_u32(index_raw, "chunk_index")?,
            section_path,
            char_count: to_u32(chunk_chars_raw, "chunk char_count")?,
            stable_chunk_id,
        });
    }

    Ok(Some(DocumentDetail {
        summary,
        description,
        breadcrumbs,
        char_count,
        clean_text,
        http_status,
        etag,
        last_modified,
        first_seen_at,
        last_changed_at,
        chunks,
    }))
}

/// Counts documents per status and total chunks belonging to `ACTIVE` documents.
pub fn status_counts(conn: &Connection) -> Result<StatusCounts, StorageError> {
    let mut counts = StatusCounts::default();
    let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM documents GROUP BY status")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let status_raw: String = row.get(0)?;
        let count_raw: i64 = row.get(1)?;
        let count = to_u64(count_raw, "status count")?;
        match DocumentStatus::from_str(&status_raw)? {
            DocumentStatus::Active => counts.active = count,
            DocumentStatus::Missing => counts.missing = count,
            DocumentStatus::Disallowed => counts.disallowed = count,
        }
    }
    drop(rows);
    drop(stmt);

    let active_chunks_raw: i64 =
        conn.query_row("SELECT COUNT(*) FROM active_document_chunks", [], |row| {
            row.get(0)
        })?;
    counts.active_chunks = to_u64(active_chunks_raw, "active_chunks")?;

    Ok(counts)
}

/// Returns `(status, etag, last_modified)` for `document_id`.
pub fn document_status_and_validators(
    conn: &Connection,
    document_id: i64,
) -> Result<(DocumentStatus, Option<String>, Option<String>), StorageError> {
    let result: Option<(String, Option<String>, Option<String>)> = conn
        .query_row(
            "SELECT status, etag, last_modified FROM documents WHERE id = ?1",
            params![document_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((status_raw, etag, last_modified)) = result else {
        return Err(StorageError::NotFound {
            what: "document",
            id: document_id,
        });
    };
    Ok((DocumentStatus::from_str(&status_raw)?, etag, last_modified))
}

/// Returns `(id, status, clean_sha256)` for an existing `canonical_url`, if present.
pub fn find_document_status_and_hash(
    conn: &Connection,
    canonical_url: &str,
) -> Result<Option<(i64, DocumentStatus, String)>, StorageError> {
    let row: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT id, status, clean_sha256 FROM documents WHERE canonical_url = ?1",
            params![canonical_url],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    match row {
        Some((id, status_raw, hash)) => {
            Ok(Some((id, DocumentStatus::from_str(&status_raw)?, hash)))
        }
        None => Ok(None),
    }
}

/// Atomically stores a crawled page, its chunks, outgoing links, and URL aliases in one transaction.
pub fn store_crawled_page(
    conn: &Connection,
    run_id: i64,
    page: &PageRecord<'_>,
    chunks: &[ChunkRecord<'_>],
    links: &[String],
    aliases: &[(&str, AliasKind)],
) -> Result<UpsertOutcome, StorageError> {
    with_tx(conn, |tx| {
        let outcome = upsert_page(tx, page, run_id)?;
        let doc_id = match outcome {
            UpsertOutcome::Inserted { id }
            | UpsertOutcome::Updated { id }
            | UpsertOutcome::Unchanged { id } => id,
        };
        replace_chunks(tx, doc_id, chunks)?;
        replace_links(tx, doc_id, links)?;
        for &(alias_url, kind) in aliases {
            add_alias(tx, alias_url, doc_id, kind)?;
        }
        Ok(outcome)
    })
}
