//! Integration tests for schema constraints, cascades, views, and repositories.

use rusqlite::params;
use s247::storage::documents::{
    AliasKind, ChunkRecord, DocumentStatus, PageRecord, StatusCounts, StatusReason, UpsertOutcome,
    add_alias, find_document_id, get_document, links_of, list_documents, mark_not_modified,
    mark_seen, replace_chunks, replace_links, set_status, status_counts, upsert_page, validators,
};
use s247::storage::runs::{
    RunCounters, RunStatus, abort_stale_runs, finish_run, latest_run, start_run,
};
use s247::storage::{StorageError, open, open_in_memory};

fn sample_page<'a>(url: &'a str, clean_text: &'a str, sha: &'a str) -> PageRecord<'a> {
    PageRecord {
        canonical_url: url,
        title: "Sample Doc",
        description: Some("Sample description"),
        breadcrumbs: Some("Home > Docs"),
        clean_text,
        raw_sha256: "raw-hash",
        clean_sha256: sha,
        http_status: 200,
        etag: Some("\"v1\""),
        last_modified: Some("Tue, 08 Dec 2026 00:00:00 GMT"),
    }
}

#[test]
fn open_file_and_in_memory_set_pragmas_and_run_migrations() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file_conn = open(dir.path().join("corpus.db")).expect("open file db");
    let mem_conn = open_in_memory().expect("open memory db");

    for (conn, expected_journal) in [(&file_conn, "wal"), (&mem_conn, "memory")] {
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .expect("fk");
        assert_eq!(fk, 1);

        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .expect("journal");
        assert_eq!(journal.to_lowercase(), expected_journal);

        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .expect("sync");
        assert_eq!(sync, 1);

        let busy: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .expect("busy");
        assert_eq!(busy, 5000);
    }
}

#[test]
fn schema_check_constraints_reject_invalid_rows() {
    let conn = open_in_memory().expect("open");
    let run_id = start_run(
        &conn,
        &["https://www.site24x7.com/help/".to_string()],
        false,
    )
    .expect("start_run");

    // Invalid crawl_runs status & dry_run
    assert!(
        conn.execute(
            "INSERT INTO crawl_runs (status, started_at, seeds) VALUES ('PAUSED', '2026-12-08T00:00:00Z', 'x')",
            [],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO crawl_runs (status, started_at, seeds, dry_run) VALUES ('RUNNING', '2026-12-08T00:00:00Z', 'x', 2)",
            [],
        )
        .is_err()
    );

    // Invalid document status
    assert!(
        conn.execute(
            "INSERT INTO documents (canonical_url, title, clean_text, raw_sha256, clean_sha256, char_count, http_status, status, status_reason, first_seen_at, last_fetched_at, last_changed_at)
             VALUES ('https://www.site24x7.com/help/bad1', 'T', 'body', 'r', 'c', 4, 200, 'DELETED', NULL, 'now', 'now', 'now')",
            [],
        )
        .is_err()
    );

    // ACTIVE with non-null reason
    assert!(
        conn.execute(
            "INSERT INTO documents (canonical_url, title, clean_text, raw_sha256, clean_sha256, char_count, http_status, status, status_reason, first_seen_at, last_fetched_at, last_changed_at)
             VALUES ('https://www.site24x7.com/help/bad2', 'T', 'body', 'r', 'c', 4, 200, 'ACTIVE', 'robots', 'now', 'now', 'now')",
            [],
        )
        .is_err()
    );

    // Non-ACTIVE without reason
    assert!(
        conn.execute(
            "INSERT INTO documents (canonical_url, title, clean_text, raw_sha256, clean_sha256, char_count, http_status, status, status_reason, first_seen_at, last_fetched_at, last_changed_at)
             VALUES ('https://www.site24x7.com/help/bad3', 'T', 'body', 'r', 'c', 4, 404, 'MISSING', NULL, 'now', 'now', 'now')",
            [],
        )
        .is_err()
    );

    // Valid doc + chunk to test chunk & embedding constraints
    let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
        &conn,
        &sample_page("https://www.site24x7.com/help/valid.html", "hello", "sha1"),
        run_id,
    )
    .expect("insert valid doc") else {
        panic!("expected Inserted");
    };

    // Zero char_count / token_estimate on chunk
    assert!(
        conn.execute(
            "INSERT INTO document_chunks (document_id, chunk_index, section_path, content, char_count, token_estimate, chunk_hash, stable_chunk_id, created_at, updated_at)
             VALUES (?1, 0, 'S', 'x', 0, 1, 'h', 'id0', 'now', 'now')",
            params![doc_id],
        )
        .is_err()
    );
    assert!(
        conn.execute(
            "INSERT INTO document_chunks (document_id, chunk_index, section_path, content, char_count, token_estimate, chunk_hash, stable_chunk_id, created_at, updated_at)
             VALUES (?1, 0, 'S', 'x', 1, 0, 'h', 'id0b', 'now', 'now')",
            params![doc_id],
        )
        .is_err()
    );

    let chunk = ChunkRecord {
        index: 0,
        heading: Some("H"),
        section_path: "Sample Doc > H",
        content: "hello",
        char_count: 5,
        token_estimate: 2,
        chunk_hash: "ch1",
        stable_chunk_id: "sc1",
    };
    replace_chunks(&conn, doc_id, &[chunk]).expect("replace_chunks");
    let chunk_id: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE stable_chunk_id = 'sc1'",
            [],
            |r| r.get(0),
        )
        .expect("chunk id");

    // dimensions = 0
    assert!(
        conn.execute(
            "INSERT INTO chunk_embeddings (document_chunk_id, stable_chunk_id, model_name, dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at)
             VALUES (?1, 'sc1', 'nomic', 0, 'f32le', X'', 'ch1', 'now', 'now')",
            params![chunk_id],
        )
        .is_err()
    );

    // wrong BLOB length (dimensions = 2 expects 8 bytes, passed 4)
    assert!(
        conn.execute(
            "INSERT INTO chunk_embeddings (document_chunk_id, stable_chunk_id, model_name, dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at)
             VALUES (?1, 'sc1', 'nomic', 2, 'f32le', X'00000000', 'ch1', 'now', 'now')",
            params![chunk_id],
        )
        .is_err()
    );

    // wrong vector_format
    assert!(
        conn.execute(
            "INSERT INTO chunk_embeddings (document_chunk_id, stable_chunk_id, model_name, dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at)
             VALUES (?1, 'sc1', 'nomic', 1, 'f64le', X'00000000', 'ch1', 'now', 'now')",
            params![chunk_id],
        )
        .is_err()
    );
}

#[test]
fn deleting_document_cascades_and_active_views_filter_inactive_rows() {
    let conn = open_in_memory().expect("open");
    let run_id = start_run(
        &conn,
        &["https://www.site24x7.com/help/".to_string()],
        false,
    )
    .expect("start_run");

    let UpsertOutcome::Inserted { id: doc_a } = upsert_page(
        &conn,
        &sample_page("https://www.site24x7.com/help/a.html", "alpha", "sha-a"),
        run_id,
    )
    .expect("insert a") else {
        panic!("expected Inserted");
    };
    let UpsertOutcome::Inserted { id: doc_b } = upsert_page(
        &conn,
        &sample_page("https://www.site24x7.com/help/b.html", "beta", "sha-b"),
        run_id,
    )
    .expect("insert b") else {
        panic!("expected Inserted");
    };

    replace_chunks(
        &conn,
        doc_a,
        &[ChunkRecord {
            index: 0,
            heading: None,
            section_path: "A",
            content: "alpha",
            char_count: 5,
            token_estimate: 2,
            chunk_hash: "ha",
            stable_chunk_id: "sca",
        }],
    )
    .expect("chunks a");
    replace_chunks(
        &conn,
        doc_b,
        &[ChunkRecord {
            index: 0,
            heading: None,
            section_path: "B",
            content: "beta",
            char_count: 4,
            token_estimate: 1,
            chunk_hash: "hb",
            stable_chunk_id: "scb",
        }],
    )
    .expect("chunks b");

    let chunk_a_id: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE stable_chunk_id = 'sca'",
            [],
            |r| r.get(0),
        )
        .expect("chunk a");

    conn.execute(
        "INSERT INTO chunk_embeddings (document_chunk_id, stable_chunk_id, model_name, dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at)
         VALUES (?1, 'sca', 'nomic-embed-text', 2, 'f32le', X'0000803F00000040', 'ha', 'now', 'now')",
        params![chunk_a_id],
    )
    .expect("insert embedding");

    add_alias(
        &conn,
        "https://www.site24x7.com/help/a-old.html",
        doc_a,
        AliasKind::Redirect,
    )
    .expect("alias");
    replace_links(
        &conn,
        doc_a,
        &[
            "https://www.site24x7.com/help/b.html".to_string(),
            "https://www.site24x7.com/help/b.html".to_string(),
        ],
    )
    .expect("links");

    set_status(
        &conn,
        doc_b,
        DocumentStatus::Missing,
        Some(StatusReason::Http404),
        run_id,
    )
    .expect("mark b missing");

    let active_docs: i64 = conn
        .query_row("SELECT COUNT(*) FROM active_documents", [], |r| r.get(0))
        .expect("active_documents");
    let active_chunks: i64 = conn
        .query_row("SELECT COUNT(*) FROM active_document_chunks", [], |r| {
            r.get(0)
        })
        .expect("active_document_chunks");
    assert_eq!(active_docs, 1);
    assert_eq!(active_chunks, 1);
    assert_eq!(
        status_counts(&conn).expect("counts"),
        StatusCounts {
            active: 1,
            missing: 1,
            disallowed: 0,
            active_chunks: 1,
        }
    );

    conn.execute("DELETE FROM documents WHERE id = ?1", params![doc_a])
        .expect("delete doc_a");

    for table in [
        "document_chunks",
        "chunk_embeddings",
        "document_url_aliases",
        "document_links",
        "chunks_fts",
    ] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .expect("count table");
        if matches!(table, "document_chunks" | "chunks_fts") {
            // doc_b still has 1 chunk
            assert_eq!(count, 1, "expected 1 row left in {table}");
        } else {
            assert_eq!(count, 0, "expected 0 rows left in {table}");
        }
    }
}

#[test]
fn replace_chunks_preserves_embeddings_for_unchanged_ids_and_rejects_duplicates() {
    let conn = open_in_memory().expect("open");
    let run_id = start_run(
        &conn,
        &["https://www.site24x7.com/help/".to_string()],
        false,
    )
    .expect("start_run");
    let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
        &conn,
        &sample_page("https://www.site24x7.com/help/x.html", "text", "sha1"),
        run_id,
    )
    .expect("upsert") else {
        panic!("expected Inserted");
    };

    let c0 = ChunkRecord {
        index: 0,
        heading: Some("Keep"),
        section_path: "Doc > Keep",
        content: "keep body",
        char_count: 9,
        token_estimate: 3,
        chunk_hash: "h0",
        stable_chunk_id: "id-keep",
    };
    let c1 = ChunkRecord {
        index: 1,
        heading: Some("Old"),
        section_path: "Doc > Old",
        content: "old body",
        char_count: 8,
        token_estimate: 2,
        chunk_hash: "h1",
        stable_chunk_id: "id-old",
    };
    let stats1 = replace_chunks(&conn, doc_id, &[c0, c1]).expect("first replace");
    assert_eq!(stats1.inserted, 2);

    let keep_row_id: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE stable_chunk_id = 'id-keep'",
            [],
            |r| r.get(0),
        )
        .expect("keep row id");
    let old_row_id: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE stable_chunk_id = 'id-old'",
            [],
            |r| r.get(0),
        )
        .expect("old row id");

    for (cid, sid, ch) in [(keep_row_id, "id-keep", "h0"), (old_row_id, "id-old", "h1")] {
        conn.execute(
            "INSERT INTO chunk_embeddings (document_chunk_id, stable_chunk_id, model_name, dimensions, vector_format, vector_data, chunk_hash, created_at, updated_at)
             VALUES (?1, ?2, 'nomic', 2, 'f32le', X'0000803F00000040', ?3, 'now', 'now')",
            params![cid, sid, ch],
        )
        .expect("insert emb");
    }

    // Duplicate stable_chunk_id in input fails before writing
    assert!(matches!(
        replace_chunks(&conn, doc_id, &[c0, c0]),
        Err(StorageError::DuplicateChunkId { .. })
    ));

    // Re-chunk with c0 kept (at index 1) and c2 new
    let c2 = ChunkRecord {
        index: 0,
        heading: Some("New"),
        section_path: "Doc > New",
        content: "new body",
        char_count: 8,
        token_estimate: 2,
        chunk_hash: "h2",
        stable_chunk_id: "id-new",
    };
    let c0_moved = ChunkRecord { index: 1, ..c0 };
    let stats2 = replace_chunks(&conn, doc_id, &[c2, c0_moved]).expect("second replace");
    assert_eq!(stats2.kept, 1);
    assert_eq!(stats2.inserted, 1);
    assert_eq!(stats2.deleted, 1);

    let keep_row_after: i64 = conn
        .query_row(
            "SELECT id FROM document_chunks WHERE stable_chunk_id = 'id-keep'",
            [],
            |r| r.get(0),
        )
        .expect("keep row after");
    assert_eq!(keep_row_after, keep_row_id);

    let emb_keep: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_embeddings WHERE stable_chunk_id = 'id-keep'",
            [],
            |r| r.get(0),
        )
        .expect("emb keep");
    let emb_old: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_embeddings WHERE stable_chunk_id = 'id-old'",
            [],
            |r| r.get(0),
        )
        .expect("emb old");
    assert_eq!(emb_keep, 1);
    assert_eq!(emb_old, 0);

    let detail = get_document(&conn, doc_id)
        .expect("get_document")
        .expect("exists");
    assert_eq!(detail.summary.chunk_count, 2);
    assert_eq!(detail.chunks[0].stable_chunk_id, "id-new");
    assert_eq!(detail.chunks[1].stable_chunk_id, "id-keep");
}

#[test]
fn upsert_status_transitions_aliases_links_validators_and_runs() {
    let mut conn = open_in_memory().expect("open");
    let run1 = start_run(
        &conn,
        &["https://www.site24x7.com/help/".to_string()],
        false,
    )
    .expect("run1");

    let url = "https://www.site24x7.com/help/page.html";
    let p1 = sample_page(url, "v1", "sha-1");
    let UpsertOutcome::Inserted { id: doc_id } = upsert_page(&conn, &p1, run1).expect("insert")
    else {
        panic!("expected Inserted");
    };

    // Unchanged when ACTIVE and same clean_sha256
    assert_eq!(
        upsert_page(&conn, &p1, run1).expect("unchanged"),
        UpsertOutcome::Unchanged { id: doc_id }
    );

    // Validators, mark_not_modified, mark_seen
    assert_eq!(
        validators(&conn, doc_id).expect("validators"),
        (
            Some("\"v1\"".to_string()),
            Some("Tue, 08 Dec 2026 00:00:00 GMT".to_string())
        )
    );
    mark_not_modified(&conn, doc_id, run1).expect("304");
    mark_seen(&conn, doc_id, run1).expect("seen");

    // Invalid status combinations rejected
    assert!(matches!(
        set_status(
            &conn,
            doc_id,
            DocumentStatus::Active,
            Some(StatusReason::Robots),
            run1
        ),
        Err(StorageError::InvalidStatus { .. })
    ));
    assert!(matches!(
        set_status(&conn, doc_id, DocumentStatus::Missing, None, run1),
        Err(StorageError::InvalidStatus { .. })
    ));
    assert!(matches!(
        set_status(&conn, doc_id, DocumentStatus::Disallowed, None, run1),
        Err(StorageError::InvalidStatus { .. })
    ));

    // Mark MISSING then re-upsert with IDENTICAL clean_sha256 -> Updated & ACTIVE
    set_status(
        &conn,
        doc_id,
        DocumentStatus::Missing,
        Some(StatusReason::Http404),
        run1,
    )
    .expect("set missing");
    assert_eq!(
        upsert_page(&conn, &p1, run1).expect("reactivate missing"),
        UpsertOutcome::Updated { id: doc_id }
    );

    // Mark DISALLOWED then re-upsert with IDENTICAL clean_sha256 -> Updated & ACTIVE
    set_status(
        &conn,
        doc_id,
        DocumentStatus::Disallowed,
        Some(StatusReason::Noindex),
        run1,
    )
    .expect("set disallowed");
    assert_eq!(
        upsert_page(&conn, &p1, run1).expect("reactivate disallowed"),
        UpsertOutcome::Updated { id: doc_id }
    );

    let detail = get_document(&conn, doc_id).expect("get").expect("some");
    assert_eq!(detail.summary.status, DocumentStatus::Active);
    assert_eq!(detail.summary.status_reason, None);

    // Aliases: canonical skipped, alias lookup works, repointing works
    add_alias(&conn, url, doc_id, AliasKind::Canonical).expect("skip canonical alias");
    assert_eq!(find_document_id(&conn, url).expect("find"), Some(doc_id));
    let alias_url = "https://www.site24x7.com/help/alias.html";
    add_alias(&conn, alias_url, doc_id, AliasKind::Normalized).expect("add alias");
    assert_eq!(
        find_document_id(&conn, alias_url).expect("find alias"),
        Some(doc_id)
    );

    let UpsertOutcome::Inserted { id: doc2 } = upsert_page(
        &conn,
        &sample_page("https://www.site24x7.com/help/doc2.html", "v2", "sha-2"),
        run1,
    )
    .expect("doc2") else {
        panic!("expected Inserted");
    };
    add_alias(&conn, alias_url, doc2, AliasKind::Redirect).expect("repoint alias");
    assert_eq!(
        find_document_id(&conn, alias_url).expect("find repointed"),
        Some(doc2)
    );

    // Links deduplicated and sorted, also works inside an explicit Transaction
    {
        let tx = conn.transaction().expect("begin tx");
        replace_links(
            &tx,
            doc_id,
            &[
                "https://www.site24x7.com/help/z.html".to_string(),
                "https://www.site24x7.com/help/a.html".to_string(),
                "https://www.site24x7.com/help/z.html".to_string(),
            ],
        )
        .expect("replace links in tx");
        tx.commit().expect("commit tx");
    }
    assert_eq!(
        links_of(&conn, doc_id).expect("links_of"),
        vec![
            "https://www.site24x7.com/help/a.html",
            "https://www.site24x7.com/help/z.html"
        ]
    );

    assert_eq!(list_documents(&conn, None, 10).expect("list").len(), 2);
    assert_eq!(
        list_documents(&conn, Some(DocumentStatus::Active), 10)
            .expect("list active")
            .len(),
        2
    );

    // Run lifecycle
    let counters = RunCounters {
        visited: 3,
        new: 2,
        updated: 0,
        unchanged: 1,
        not_modified: 0,
        missing: 0,
        disallowed: 0,
        failed: 0,
    };
    assert!(matches!(
        finish_run(&conn, run1, RunStatus::Running, &counters, None),
        Err(StorageError::InvalidStatus { .. })
    ));
    finish_run(&conn, run1, RunStatus::Completed, &counters, None).expect("finish_run");

    let run2 =
        start_run(&conn, &["https://www.site24x7.com/help/".to_string()], true).expect("run2");
    assert_eq!(abort_stale_runs(&conn).expect("abort stale"), 1);
    let latest = latest_run(&conn).expect("latest").expect("some");
    assert_eq!(latest.id, run2);
    assert_eq!(latest.status, RunStatus::Aborted);
    assert!(latest.dry_run);
    assert_eq!(
        latest.error_summary.as_deref(),
        Some("aborted: process ended before the run finished")
    );
}
