//! End-to-end offline ingestion pipeline test: extract -> chunk -> store -> re-chunk.

use rusqlite::params;
use s247::crawler::chunk::{Chunk, ChunkingConfig, chunk_document};
use s247::crawler::extract::{ExtractConfig, extract};
use s247::hashing::sha256_hex;
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, get_document, replace_chunks, upsert_page,
};
use s247::storage::open_in_memory;
use s247::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

const HELP_ARTICLE_HTML: &str = include_str!("fixtures/help_article.html");

fn to_chunk_records<'a>(chunks: &'a [Chunk]) -> Vec<ChunkRecord<'a>> {
    chunks
        .iter()
        .map(|c| ChunkRecord {
            index: c.index,
            heading: c.heading.as_deref(),
            section_path: &c.section_path,
            content: &c.content,
            char_count: c.char_count,
            token_estimate: c.token_estimate,
            chunk_hash: &c.chunk_hash,
            stable_chunk_id: &c.stable_chunk_id,
        })
        .collect()
}

#[test]
fn extract_chunk_store_and_rechunk_preserves_unchanged_embeddings() {
    let canonical_url = "https://www.site24x7.com/help/admin/server-monitor-setup.html";
    let extract_cfg = ExtractConfig::default();
    let chunk_cfg = ChunkingConfig::default();

    // 1. Extract fixture
    let page1 = extract(HELP_ARTICLE_HTML, &extract_cfg).expect("extract v1");
    // 2. Chunk it
    let chunks1 =
        chunk_document(canonical_url, &page1.title, &page1.blocks, &chunk_cfg).expect("chunk v1");
    assert!(
        chunks1.len() >= 2,
        "expected at least 2 chunks so last section is separate from chunk 0"
    );

    // 3. Open in-memory store, start run, upsert page (Inserted), replace_chunks
    let conn = open_in_memory().expect("open_in_memory");
    let run1 = start_run(&conn, &[canonical_url.to_string()], false).expect("start run 1");

    let raw_sha1 = sha256_hex(HELP_ARTICLE_HTML.as_bytes());
    let rec1 = PageRecord {
        canonical_url,
        title: &page1.title,
        description: page1.description.as_deref(),
        breadcrumbs: page1.breadcrumbs.as_deref(),
        clean_text: &page1.clean_text,
        raw_sha256: &raw_sha1,
        clean_sha256: &page1.clean_sha256,
        http_status: 200,
        etag: Some("\"etag-1\""),
        last_modified: Some("Tue, 08 Dec 2026 00:00:00 GMT"),
    };
    let doc_id = match upsert_page(&conn, &rec1, run1).expect("upsert 1") {
        UpsertOutcome::Inserted { id } => id,
        other => panic!("expected Inserted, got {other:?}"),
    };
    let chunk_records1 = to_chunk_records(&chunks1);
    let stats1 = replace_chunks(&conn, doc_id, &chunk_records1).expect("replace_chunks 1");
    assert_eq!(stats1.inserted, chunks1.len());

    // 4. Insert fake chunk_embeddings rows (dims 2, 8-byte BLOB) for chunk 0 and last chunk
    let chunk0_id_before: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE document_id = ?1 AND chunk_index = 0",
            params![doc_id],
            |r| r.get(0),
        )
        .expect("chunk 0 row id");
    let last_idx = chunks1.len() - 1;
    let last_chunk_stable_before = chunks1[last_idx].stable_chunk_id.clone();
    let last_chunk_id_before: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE document_id = ?1 AND stable_chunk_id = ?2",
            params![doc_id, last_chunk_stable_before],
            |r| r.get(0),
        )
        .expect("last chunk row id");
    assert_ne!(chunk0_id_before, last_chunk_id_before);

    let fake_blob: [u8; 8] = [0x00, 0x00, 0x80, 0x3F, 0x00, 0x00, 0x00, 0x40];
    for (row_id, chunk) in [
        (chunk0_id_before, &chunks1[0]),
        (last_chunk_id_before, &chunks1[last_idx]),
    ] {
        conn.execute(
            "INSERT INTO chunk_embeddings (
               document_chunk_id, stable_chunk_id, model_name, model_digest,
               dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at
             ) VALUES (?1, ?2, 'nomic-embed-text', 'sha256:test', 2, 'f32le', ?3, ?4, 'now', 'now')",
            params![row_id, chunk.stable_chunk_id, &fake_blob[..], chunk.chunk_hash],
        )
        .expect("insert fake embedding");
    }

    finish_run(
        &conn,
        run1,
        RunStatus::Completed,
        &RunCounters {
            visited: 1,
            new: 1,
            ..RunCounters::default()
        },
        None,
    )
    .expect("finish run 1");

    // 5. Modify the fixture's LAST section text only. Re-extract, re-chunk, upsert (Updated), replace_chunks.
    let modified_html = HELP_ARTICLE_HTML.replace(
        "Review historical CPU, memory, and disk utilization baselines over a full seven-day window before tightening alert thresholds on production hosts. Setting overly aggressive warning values causes alert fatigue during routine nightly backups and batch processing jobs.",
        "Updated threshold policy: evaluate 30-day percentile utilization metrics before lowering warning limits, configure maintenance windows for planned batch workloads, and confirm escalation contacts receive test notifications before enabling critical alerts.",
    );
    assert_ne!(modified_html, HELP_ARTICLE_HTML);

    let page2 = extract(&modified_html, &extract_cfg).expect("extract v2");
    let chunks2 =
        chunk_document(canonical_url, &page2.title, &page2.blocks, &chunk_cfg).expect("chunk v2");
    assert_eq!(chunks2[0].stable_chunk_id, chunks1[0].stable_chunk_id);
    assert_ne!(
        chunks2.last().expect("last v2").stable_chunk_id,
        last_chunk_stable_before
    );

    let run2 = start_run(&conn, &[canonical_url.to_string()], false).expect("start run 2");
    let raw_sha2 = sha256_hex(modified_html.as_bytes());
    let rec2 = PageRecord {
        canonical_url,
        title: &page2.title,
        description: page2.description.as_deref(),
        breadcrumbs: page2.breadcrumbs.as_deref(),
        clean_text: &page2.clean_text,
        raw_sha256: &raw_sha2,
        clean_sha256: &page2.clean_sha256,
        http_status: 200,
        etag: Some("\"etag-2\""),
        last_modified: Some("Tue, 08 Dec 2026 01:00:00 GMT"),
    };
    assert_eq!(
        upsert_page(&conn, &rec2, run2).expect("upsert 2"),
        UpsertOutcome::Updated { id: doc_id }
    );

    let chunk_records2 = to_chunk_records(&chunks2);
    let stats2 = replace_chunks(&conn, doc_id, &chunk_records2).expect("replace_chunks 2");

    // 6. Assert chunk 0 kept its row id and embedding, changed chunk's embedding is gone, stats.kept >= 1
    assert!(stats2.kept >= 1);
    assert_eq!(stats2.deleted, 1);
    assert_eq!(stats2.inserted, 1);

    let chunk0_id_after: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE document_id = ?1 AND chunk_index = 0",
            params![doc_id],
            |r| r.get(0),
        )
        .expect("chunk 0 row id after");
    assert_eq!(chunk0_id_after, chunk0_id_before);

    let kept_emb_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_embeddings WHERE document_chunk_id = ?1",
            params![chunk0_id_before],
            |r| r.get(0),
        )
        .expect("kept embedding count");
    assert_eq!(kept_emb_count, 1);

    let deleted_emb_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_embeddings WHERE stable_chunk_id = ?1",
            params![last_chunk_stable_before],
            |r| r.get(0),
        )
        .expect("deleted embedding count");
    assert_eq!(deleted_emb_count, 0);

    let detail = get_document(&conn, doc_id)
        .expect("get_document")
        .expect("doc present");
    assert_eq!(
        usize::try_from(detail.summary.chunk_count).expect("u32->usize"),
        chunks2.len()
    );

    // 7. Re-upsert identical page and expect Unchanged
    assert_eq!(
        upsert_page(&conn, &rec2, run2).expect("upsert 3"),
        UpsertOutcome::Unchanged { id: doc_id }
    );
}
