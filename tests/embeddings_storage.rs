//! Integration tests for embedding persistence, coverage, and vector loading.

use rusqlite::{Connection, params};
use s247::storage::documents::{
    ChunkRecord, DocumentStatus, PageRecord, StatusReason, UpsertOutcome, replace_chunks,
    set_status, upsert_page,
};
use s247::storage::embeddings::{
    Coverage, EmbeddingRow, coverage, load_vectors, pending_chunks, upsert_embeddings,
};
use s247::storage::runs::start_run;
use s247::storage::{StorageError, open};

fn sample_page<'a>(
    url: &'a str,
    title: &'a str,
    clean_text: &'a str,
    sha: &'a str,
) -> PageRecord<'a> {
    PageRecord {
        canonical_url: url,
        title,
        description: None,
        breadcrumbs: None,
        clean_text,
        raw_sha256: "raw",
        clean_sha256: sha,
        http_status: 200,
        etag: None,
        last_modified: None,
    }
}

fn seed_doc_with_chunks(
    conn: &Connection,
    run_id: i64,
    url: &str,
    title: &str,
    chunks: &[ChunkRecord<'_>],
) -> i64 {
    let UpsertOutcome::Inserted { id: doc_id } =
        upsert_page(conn, &sample_page(url, title, "body", "clean-sha"), run_id)
            .expect("insert page")
    else {
        panic!("expected Inserted");
    };
    replace_chunks(conn, doc_id, chunks).expect("replace chunks");
    doc_id
}

#[test]
fn pending_upsert_rechunk_digest_force_status_coverage_and_roundtrip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    let c1 = ChunkRecord {
        index: 0,
        heading: Some("Alerts"),
        section_path: "Alerts > Setup",
        content: "Configure alert rules.",
        char_count: 22,
        token_estimate: 6,
        chunk_hash: "hash-1",
        stable_chunk_id: "stable-1",
    };
    let c2 = ChunkRecord {
        index: 1,
        heading: Some("Escalation"),
        section_path: "Alerts > Escalation",
        content: "Escalate unacknowledged alerts.",
        char_count: 31,
        token_estimate: 8,
        chunk_hash: "hash-2",
        stable_chunk_id: "stable-2",
    };
    let doc1 = seed_doc_with_chunks(
        &conn,
        run_id,
        "https://www.site24x7.com/help/alerts.html",
        "Alerts",
        &[c1, c2],
    );

    let model = "nomic-embed-text";
    let digest_v1 = Some("sha256:aaa111");

    // 1. Initially both chunks are pending; coverage is 0 / 2.
    let pending = pending_chunks(&conn, model, digest_v1, false).expect("pending");
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].stable_chunk_id, "stable-1");
    assert_eq!(pending[1].stable_chunk_id, "stable-2");
    assert_eq!(
        coverage(&conn, model, digest_v1).expect("coverage before"),
        Coverage {
            active_chunks: 2,
            current: 0,
            dimensions: vec![],
        }
    );

    // Empty vector is rejected before writing.
    let err = upsert_embeddings(
        &conn,
        &[EmbeddingRow {
            chunk_id: pending[0].chunk_id,
            stable_chunk_id: &pending[0].stable_chunk_id,
            chunk_hash: &pending[0].chunk_hash,
            model_name: model,
            model_digest: digest_v1,
            vector: &[],
        }],
    )
    .expect_err("empty vector must fail");
    assert!(matches!(err, StorageError::InvalidStatus { .. }));
    assert_eq!(
        pending_chunks(&conn, model, digest_v1, false)
            .expect("pending after err")
            .len(),
        2
    );

    // 2. Upsert both vectors, verify nothing pending, byte-exact roundtrip, and created_at vs updated_at.
    let vec1 = vec![0.125_f32, -0.5, 1.25, 0.0];
    let vec2 = vec![-1.0_f32, 0.25, 0.75, 2.5];
    let upserted = upsert_embeddings(
        &conn,
        &[
            EmbeddingRow {
                chunk_id: pending[0].chunk_id,
                stable_chunk_id: &pending[0].stable_chunk_id,
                chunk_hash: &pending[0].chunk_hash,
                model_name: model,
                model_digest: digest_v1,
                vector: &vec1,
            },
            EmbeddingRow {
                chunk_id: pending[1].chunk_id,
                stable_chunk_id: &pending[1].stable_chunk_id,
                chunk_hash: &pending[1].chunk_hash,
                model_name: model,
                model_digest: digest_v1,
                vector: &vec2,
            },
        ],
    )
    .expect("upsert");
    assert_eq!(upserted, 2);

    assert!(
        pending_chunks(&conn, model, digest_v1, false)
            .expect("none pending")
            .is_empty()
    );
    assert_eq!(
        coverage(&conn, model, digest_v1).expect("full coverage"),
        Coverage {
            active_chunks: 2,
            current: 2,
            dimensions: vec![4],
        }
    );

    let loaded = load_vectors(&conn, model).expect("load_vectors");
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].title, "Alerts");
    assert_eq!(loaded[0].url, "https://www.site24x7.com/help/alerts.html");
    assert_eq!(loaded[0].section_path, "Alerts > Setup");
    assert_eq!(loaded[0].content, "Configure alert rules.");
    for (got, expected) in loaded[0].vector.iter().zip(vec1.iter()) {
        assert_eq!(got.to_bits(), expected.to_bits());
    }
    for (got, expected) in loaded[1].vector.iter().zip(vec2.iter()) {
        assert_eq!(got.to_bits(), expected.to_bits());
    }

    // 3. force=true returns every active chunk even when current.
    assert_eq!(
        pending_chunks(&conn, model, digest_v1, true)
            .expect("force")
            .len(),
        2
    );

    // 4. Digest change makes existing rows pending again.
    let digest_v2 = Some("sha256:bbb222");
    assert_eq!(
        pending_chunks(&conn, model, digest_v2, false)
            .expect("digest change")
            .len(),
        2
    );
    assert_eq!(
        coverage(&conn, model, digest_v2).expect("cov with new digest"),
        Coverage {
            active_chunks: 2,
            current: 0,
            dimensions: vec![],
        }
    );
    // Re-upserting preserves created_at on conflict update.
    let created_before: String = conn
        .query_row(
            "SELECT created_at FROM chunk_embeddings WHERE document_chunk_id = ?1",
            params![pending[0].chunk_id],
            |r| r.get(0),
        )
        .expect("created_at");
    upsert_embeddings(
        &conn,
        &[
            EmbeddingRow {
                chunk_id: pending[0].chunk_id,
                stable_chunk_id: &pending[0].stable_chunk_id,
                chunk_hash: &pending[0].chunk_hash,
                model_name: model,
                model_digest: digest_v2,
                vector: &vec1,
            },
            EmbeddingRow {
                chunk_id: pending[1].chunk_id,
                stable_chunk_id: &pending[1].stable_chunk_id,
                chunk_hash: &pending[1].chunk_hash,
                model_name: model,
                model_digest: digest_v2,
                vector: &vec2,
            },
        ],
    )
    .expect("re-upsert");
    let created_after: String = conn
        .query_row(
            "SELECT created_at FROM chunk_embeddings WHERE document_chunk_id = ?1",
            params![pending[0].chunk_id],
            |r| r.get(0),
        )
        .expect("created_at after");
    assert_eq!(created_after, created_before);

    // 5. Changed chunk content causes replace_chunks to delete old chunk (cascading embedding) and insert new chunk.
    let c2_edited = ChunkRecord {
        index: 1,
        heading: Some("Escalation"),
        section_path: "Alerts > Escalation",
        content: "Escalate unacknowledged alerts after 5 minutes.",
        char_count: 48,
        token_estimate: 12,
        chunk_hash: "hash-2-v2",
        stable_chunk_id: "stable-2-v2",
    };
    replace_chunks(&conn, doc1, &[c1, c2_edited]).expect("replace changed chunk");

    let old_emb_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunk_embeddings WHERE stable_chunk_id = 'stable-2'",
            [],
            |r| r.get(0),
        )
        .expect("old emb gone");
    assert_eq!(old_emb_count, 0);

    let pending_after_edit = pending_chunks(&conn, model, digest_v2, false).expect("pending edit");
    assert_eq!(pending_after_edit.len(), 1);
    assert_eq!(pending_after_edit[0].stable_chunk_id, "stable-2-v2");
    assert_eq!(
        coverage(&conn, model, digest_v2).expect("cov after edit"),
        Coverage {
            active_chunks: 2,
            current: 1,
            dimensions: vec![4],
        }
    );

    // 6. Stale chunk_hash in chunk_embeddings is excluded from load_vectors and counted as pending.
    conn.execute(
        "UPDATE chunk_embeddings SET chunk_hash = 'stale-hash' WHERE stable_chunk_id = 'stable-1'",
        [],
    )
    .expect("corrupt hash");
    assert!(
        load_vectors(&conn, model)
            .expect("load excludes stale")
            .is_empty()
    );
    assert_eq!(
        pending_chunks(&conn, model, digest_v2, false)
            .expect("stale hash is pending")
            .len(),
        2
    );

    // Re-embed c1 and c2_edited, plus add two more docs to test MISSING and DISALLOWED exclusions.
    let pending_now = pending_chunks(&conn, model, digest_v2, false).expect("pending now");
    upsert_embeddings(
        &conn,
        &[
            EmbeddingRow {
                chunk_id: pending_now[0].chunk_id,
                stable_chunk_id: &pending_now[0].stable_chunk_id,
                chunk_hash: &pending_now[0].chunk_hash,
                model_name: model,
                model_digest: digest_v2,
                vector: &vec1,
            },
            EmbeddingRow {
                chunk_id: pending_now[1].chunk_id,
                stable_chunk_id: &pending_now[1].stable_chunk_id,
                chunk_hash: &pending_now[1].chunk_hash,
                model_name: model,
                model_digest: digest_v2,
                vector: &vec2,
            },
        ],
    )
    .expect("re-embed doc1");

    let doc_missing = seed_doc_with_chunks(
        &conn,
        run_id,
        "https://www.site24x7.com/help/missing.html",
        "Missing",
        &[ChunkRecord {
            index: 0,
            heading: None,
            section_path: "Missing",
            content: "Missing page content.",
            char_count: 21,
            token_estimate: 6,
            chunk_hash: "hash-missing",
            stable_chunk_id: "stable-missing",
        }],
    );
    let doc_disallowed = seed_doc_with_chunks(
        &conn,
        run_id,
        "https://www.site24x7.com/help/disallowed.html",
        "Disallowed",
        &[ChunkRecord {
            index: 0,
            heading: None,
            section_path: "Disallowed",
            content: "Disallowed page content.",
            char_count: 24,
            token_estimate: 6,
            chunk_hash: "hash-disallowed",
            stable_chunk_id: "stable-disallowed",
        }],
    );

    // Embed them while active, then mark MISSING / DISALLOWED.
    let pending_extra = pending_chunks(&conn, model, digest_v2, false).expect("pending extra");
    assert_eq!(pending_extra.len(), 2);
    upsert_embeddings(
        &conn,
        &pending_extra
            .iter()
            .map(|p| EmbeddingRow {
                chunk_id: p.chunk_id,
                stable_chunk_id: &p.stable_chunk_id,
                chunk_hash: &p.chunk_hash,
                model_name: model,
                model_digest: digest_v2,
                vector: &vec1,
            })
            .collect::<Vec<_>>(),
    )
    .expect("embed extra");

    set_status(
        &conn,
        doc_missing,
        DocumentStatus::Missing,
        Some(StatusReason::Http404),
        run_id,
    )
    .expect("set missing");
    set_status(
        &conn,
        doc_disallowed,
        DocumentStatus::Disallowed,
        Some(StatusReason::Noindex),
        run_id,
    )
    .expect("set disallowed");

    assert!(
        pending_chunks(&conn, model, digest_v2, true)
            .expect("force excludes inactive")
            .iter()
            .all(|p| p.stable_chunk_id != "stable-missing"
                && p.stable_chunk_id != "stable-disallowed")
    );
    let active_vectors = load_vectors(&conn, model).expect("load active vectors");
    assert_eq!(active_vectors.len(), 2);
    assert!(
        active_vectors
            .iter()
            .all(|v| v.stable_chunk_id != "stable-missing"
                && v.stable_chunk_id != "stable-disallowed")
    );
    assert_eq!(
        coverage(&conn, model, digest_v2).expect("cov excludes inactive"),
        Coverage {
            active_chunks: 2,
            current: 2,
            dimensions: vec![4],
        }
    );

    // 7. Undecodable (non-finite) stored vector is skipped with warning and never panics.
    conn.execute(
        "UPDATE chunk_embeddings
         SET dimensions = 1, vector_data = X'0000C07F'
         WHERE stable_chunk_id = 'stable-1'",
        [],
    )
    .expect("inject NaN vector");
    let loaded_after_nan = load_vectors(&conn, model).expect("load skips NaN");
    assert_eq!(loaded_after_nan.len(), 1);
    assert_eq!(loaded_after_nan[0].stable_chunk_id, "stable-2-v2");
}
