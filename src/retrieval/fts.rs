use std::collections::HashSet;

use rusqlite::{Connection, params};

use crate::retrieval::search::SearchHit;
use crate::storage::StorageError;

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how",
    "i", "in", "is", "it", "my", "of", "on", "or", "the", "to", "what", "when", "where", "which",
    "who", "why", "with", "you", "your",
];

/// Tokenizes a user query into deduplicated lowercase alphanumeric search terms.
pub fn extract_terms(query: &str) -> Vec<String> {
    let all_tokens: Vec<String> = dedupe_preserve_order(
        query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|part| !part.is_empty())
            .map(str::to_ascii_lowercase),
    );
    if all_tokens.is_empty() {
        return Vec::new();
    }

    let filtered: Vec<String> = all_tokens
        .iter()
        .filter(|tok| !STOPWORDS.contains(&tok.as_str()))
        .cloned()
        .collect();

    if filtered.is_empty() {
        all_tokens
    } else {
        filtered
    }
}

/// Searches `chunks_fts` joined with active documents and chunks, returning normalized scores in `(0, 1)`.
///
/// When `allow_single_term_or` is false (used for RAG abstention), multi-term queries fall back from
/// `AND` to `OR` only when `terms.len() >= 3` and at least two distinct terms appear in the hit.
pub fn search_fts(
    conn: &Connection,
    query: &str,
    top_k: usize,
    threshold: Option<f64>,
    allow_single_term_or: bool,
) -> Result<Vec<SearchHit>, StorageError> {
    if top_k == 0 {
        return Ok(Vec::new());
    }

    let terms = extract_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }

    let and_expr = build_fts_expr(&terms, " AND ");
    let mut rows = query_fts(conn, &and_expr, top_k)?;

    if rows.len() < top_k && terms.len() > 1 {
        let can_or = allow_single_term_or || terms.len() >= 3;
        if can_or {
            let or_expr = build_fts_expr(&terms, " OR ");
            let fetch_limit = top_k.saturating_mul(4).max(20);
            let mut seen: HashSet<i64> = rows.iter().map(|r| r.chunk_id).collect();
            let or_rows = query_fts(conn, &or_expr, fetch_limit)?;
            let min_matches = if allow_single_term_or { 1 } else { 2 };

            for row in or_rows {
                if seen.contains(&row.chunk_id) {
                    continue;
                }
                if count_matched_terms(&terms, &row) >= min_matches {
                    seen.insert(row.chunk_id);
                    rows.push(row);
                    if rows.len() >= top_k {
                        break;
                    }
                }
            }
        }
    }

    let mut hits = Vec::with_capacity(rows.len());
    for (idx, row) in rows.into_iter().enumerate() {
        if let Some(min) = threshold
            && row.score < min
        {
            continue;
        }
        hits.push(SearchHit {
            rank: idx + 1,
            score: row.score,
            chunk_id: row.chunk_id,
            document_id: row.document_id,
            stable_chunk_id: row.stable_chunk_id,
            title: row.title,
            section_path: row.section_path,
            url: row.url,
            content: row.content,
        });
    }

    for (idx, hit) in hits.iter_mut().enumerate() {
        hit.rank = idx + 1;
    }

    Ok(hits)
}

struct RawFtsRow {
    chunk_id: i64,
    document_id: i64,
    stable_chunk_id: String,
    title: String,
    section_path: String,
    url: String,
    content: String,
    score: f64,
}

fn query_fts(
    conn: &Connection,
    fts_expr: &str,
    limit: usize,
) -> Result<Vec<RawFtsRow>, StorageError> {
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT c.id, c.document_id, c.stable_chunk_id, d.title, c.section_path,
                d.canonical_url, c.content, bm25(chunks_fts, 3.0, 2.0, 1.0) AS rank_score
         FROM chunks_fts
         JOIN document_chunks c ON c.id = chunks_fts.rowid
         JOIN documents d ON d.id = c.document_id
         WHERE chunks_fts MATCH ?1 AND d.status = 'ACTIVE'
         ORDER BY rank_score ASC, c.stable_chunk_id ASC
         LIMIT ?2",
    )?;

    let mapped = stmt.query_map(params![fts_expr, limit_i64], |row| {
        let bm25_val: f64 = row.get(7)?;
        let positive = (-bm25_val).max(0.001);
        let score = (positive / (1.0 + positive)).clamp(0.0, 0.999);
        Ok(RawFtsRow {
            chunk_id: row.get(0)?,
            document_id: row.get(1)?,
            stable_chunk_id: row.get(2)?,
            title: row.get(3)?,
            section_path: row.get(4)?,
            url: row.get(5)?,
            content: row.get(6)?,
            score,
        })
    })?;

    let mut out = Vec::new();
    for item in mapped {
        out.push(item?);
    }
    Ok(out)
}

fn build_fts_expr(terms: &[String], op: &str) -> String {
    terms
        .iter()
        .map(|term| format!("\"{}\"", term.replace('"', "")))
        .collect::<Vec<_>>()
        .join(op)
}

fn count_matched_terms(terms: &[String], row: &RawFtsRow) -> usize {
    let hay = format!(
        "{} {} {}",
        row.title.to_ascii_lowercase(),
        row.section_path.to_ascii_lowercase(),
        row.content.to_ascii_lowercase()
    );
    terms
        .iter()
        .filter(|term| {
            let prefix_len = if term.len() >= 5 { 4 } else { term.len() };
            let stem = &term[..prefix_len];
            hay.contains(stem)
        })
        .count()
}

fn dedupe_preserve_order(iter: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in iter {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{extract_terms, search_fts};
    use crate::crawler::chunk::embedding_input;
    use crate::hashing::sha256_hex;
    use crate::storage::documents::{
        ChunkRecord, DocumentStatus, PageRecord, StatusReason, UpsertOutcome, replace_chunks,
        set_status, upsert_page,
    };
    use crate::storage::open_in_memory;
    use crate::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

    #[test]
    fn extract_terms_strips_punctuation_stopwords_and_duplicates() {
        assert_eq!(
            extract_terms("How can I install the Linux agent over SSH?"),
            vec!["install", "linux", "agent", "over", "ssh"]
        );
        assert_eq!(extract_terms("what is it"), vec!["what", "is", "it"]);
        assert!(extract_terms("??? ...").is_empty());
    }

    #[test]
    fn fts_search_finds_active_chunks_ignores_inactive_and_abstains_off_topic() {
        let conn = open_in_memory().expect("open");
        let run_id =
            start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("run");

        let pages = [
            (
                "https://www.site24x7.com/help/admin/ssh.html",
                "Remote Installation using SSH",
                "Admin > Remote SSH",
                "Install the Linux server agent remotely over SSH using servers.txt.",
                "s-ssh",
                true,
            ),
            (
                "https://www.site24x7.com/help/admin/deleted.html",
                "Deleted SSH doc",
                "Admin > Deleted",
                "SSH installation guide that became missing.",
                "s-del",
                false,
            ),
        ];

        for (url, title, section, content, stable_id, active) in pages {
            let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
                &conn,
                &PageRecord {
                    canonical_url: url,
                    title,
                    description: None,
                    breadcrumbs: None,
                    clean_text: content,
                    raw_sha256: "raw",
                    clean_sha256: url,
                    http_status: 200,
                    etag: None,
                    last_modified: None,
                },
                run_id,
            )
            .expect("upsert") else {
                panic!("expected Inserted");
            };
            let hash = sha256_hex(embedding_input(section, content).as_bytes());
            replace_chunks(
                &conn,
                doc_id,
                &[ChunkRecord {
                    index: 0,
                    heading: Some(title),
                    section_path: section,
                    content,
                    char_count: u32::try_from(content.chars().count()).expect("len"),
                    token_estimate: 10,
                    chunk_hash: &hash,
                    stable_chunk_id: stable_id,
                }],
            )
            .expect("chunks");
            if !active {
                set_status(
                    &conn,
                    doc_id,
                    DocumentStatus::Missing,
                    Some(StatusReason::Http404),
                    run_id,
                )
                .expect("set missing");
            }
        }
        finish_run(
            &conn,
            run_id,
            RunStatus::Completed,
            &RunCounters::default(),
            None,
        )
        .expect("finish");

        let hits = search_fts(
            &conn,
            "How can I install the Linux agent remotely over SSH?",
            5,
            None,
            false,
        )
        .expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].stable_chunk_id, "s-ssh");

        let off_topic =
            search_fts(&conn, "What is the capital of France?", 5, None, false).expect("off topic");
        assert!(off_topic.is_empty());
    }
}
