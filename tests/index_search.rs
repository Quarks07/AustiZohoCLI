//! Integration tests for `index_chunks` and `search_chunks` using an offline deterministic provider.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use rusqlite::Connection;
use s247::crawler::chunk::embedding_input;
use s247::hashing::sha256_hex;
use s247::ollama::OllamaError;
use s247::retrieval::embedder::{DOCUMENT_PREFIX, EmbedError, EmbeddingProvider, QUERY_PREFIX};
use s247::retrieval::indexer::{IndexOptions, index_chunks};
use s247::retrieval::search::search_chunks;
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
};
use s247::storage::embeddings::load_vectors;
use s247::storage::open_in_memory;
use s247::storage::runs::start_run;

const DIMS: usize = 64;

fn bow_embed(raw: &str) -> Vec<f32> {
    let text = raw
        .strip_prefix(DOCUMENT_PREFIX)
        .or_else(|| raw.strip_prefix(QUERY_PREFIX))
        .unwrap_or(raw);
    let mut vec = vec![0.0_f32; DIMS];
    for token in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        let lower = token.to_ascii_lowercase();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in lower.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let idx = (h as usize) % DIMS;
        vec[idx] += 1.0;
    }
    let norm = vec
        .iter()
        .map(|v| f64::from(*v) * f64::from(*v))
        .sum::<f64>()
        .sqrt();
    if norm > 0.0 {
        for v in &mut vec {
            *v = (f64::from(*v) / norm) as f32;
        }
    } else {
        vec[0] = 1.0;
    }
    vec
}

#[derive(Default)]
struct FakeProvider {
    calls: AtomicUsize,
    batch_outcomes: Mutex<Vec<Result<(), EmbedError>>>,
    fixed_vector: Option<Vec<f32>>,
}

impl FakeProvider {
    fn new() -> Self {
        Self::default()
    }

    fn with_fixed_vector(vec: Vec<f32>) -> Self {
        Self {
            fixed_vector: Some(vec),
            ..Self::default()
        }
    }

    fn with_outcomes(outcomes: Vec<Result<(), EmbedError>>) -> Self {
        Self {
            batch_outcomes: Mutex::new(outcomes),
            ..Self::default()
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl EmbeddingProvider for FakeProvider {
    fn model_name(&self) -> &str {
        "nomic-embed-text"
    }

    fn embed_documents(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let next = {
            let mut guard = self.batch_outcomes.lock().expect("lock outcomes");
            if guard.is_empty() {
                None
            } else {
                Some(guard.remove(0))
            }
        };
        if let Some(Err(err)) = next {
            return Err(err);
        }
        Ok(texts
            .iter()
            .map(|t| self.fixed_vector.clone().unwrap_or_else(|| bow_embed(t)))
            .collect())
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(self.fixed_vector.clone().unwrap_or_else(|| bow_embed(text)))
    }
}

fn make_chunk<'a>(
    index: u32,
    section_path: &'a str,
    content: &'a str,
    stable_id: &'a str,
) -> (ChunkRecord<'a>, String) {
    let input = embedding_input(section_path, content);
    let hash = sha256_hex(input.as_bytes());
    let chars = u32::try_from(content.chars().count()).expect("chars");
    let rec = ChunkRecord {
        index,
        heading: Some(section_path),
        section_path,
        content,
        char_count: chars.max(1),
        token_estimate: chars.div_ceil(4).max(1),
        chunk_hash: "",
        stable_chunk_id: stable_id,
    };
    (rec, hash)
}

fn seed_doc(
    conn: &Connection,
    run_id: i64,
    url: &str,
    title: &str,
    items: &[(u32, &str, &str, &str)],
) -> i64 {
    let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
        conn,
        &PageRecord {
            canonical_url: url,
            title,
            description: None,
            breadcrumbs: None,
            clean_text: "body",
            raw_sha256: "raw",
            clean_sha256: url,
            http_status: 200,
            etag: None,
            last_modified: None,
        },
        run_id,
    )
    .expect("insert page") else {
        panic!("expected Inserted");
    };

    let mut owned = Vec::with_capacity(items.len());
    for &(idx, section, content, stable_id) in items {
        owned.push(make_chunk(idx, section, content, stable_id));
    }
    let records: Vec<ChunkRecord<'_>> = owned
        .iter()
        .map(|(rec, hash)| ChunkRecord {
            chunk_hash: hash.as_str(),
            ..*rec
        })
        .collect();
    replace_chunks(conn, doc_id, &records).expect("replace_chunks");
    doc_id
}

#[test]
fn index_search_reindex_edit_and_dry_run() {
    let conn = open_in_memory().expect("open memory db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    let alerts_doc = seed_doc(
        &conn,
        run_id,
        "https://www.site24x7.com/help/alerts.html",
        "Alert Settings",
        &[
            (
                0,
                "Alert Settings > Thresholds",
                "Configure alert notification thresholds and escalation policies for monitors.",
                "chunk-alerts",
            ),
            (
                1,
                "Alert Settings > Quiet Hours",
                "Mute alert emails during scheduled maintenance windows.",
                "chunk-quiet",
            ),
        ],
    );
    seed_doc(
        &conn,
        run_id,
        "https://www.site24x7.com/help/server.html",
        "Server Agent",
        &[(
            0,
            "Server Agent > Linux Install",
            "Install the Linux server monitoring daemon using curl and bash.",
            "chunk-server",
        )],
    );

    let provider = FakeProvider::new();
    let digest = Some("sha256:digest-v1");

    // Dry run calls provider 0 times.
    let dry = index_chunks(
        &conn,
        &provider,
        digest,
        &IndexOptions {
            batch_size: 2,
            force: false,
            dry_run: true,
        },
        &mut |_, _| {},
    )
    .expect("dry run");
    assert_eq!(provider.call_count(), 0);
    assert!(dry.dry_run);
    assert_eq!(dry.active_chunks, 3);
    assert_eq!(dry.pending, 3);
    assert_eq!(dry.embedded, 0);
    assert_eq!(dry.skipped, 0);
    assert_eq!(dry.coverage_current, 0);

    // Index all 3 chunks across 2 batches (batch_size=2).
    let mut progress_steps = Vec::new();
    let report = index_chunks(
        &conn,
        &provider,
        digest,
        &IndexOptions {
            batch_size: 2,
            force: false,
            dry_run: false,
        },
        &mut |done, total| progress_steps.push((done, total)),
    )
    .expect("index");
    assert_eq!(provider.call_count(), 2);
    assert_eq!(progress_steps, vec![(2, 3), (3, 3)]);
    assert_eq!(report.active_chunks, 3);
    assert_eq!(report.pending, 3);
    assert_eq!(report.embedded, 3);
    assert_eq!(report.skipped, 0);
    assert_eq!(report.failed, 0);
    assert_eq!(report.coverage_current, 3);
    assert_eq!(report.dimensions, vec![DIMS as u32]);

    // Search ranks the alert thresholds chunk first.
    let hits = search_chunks(
        &conn,
        &provider,
        "alert notification thresholds escalation",
        5,
        None,
    )
    .expect("search");
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].rank, 1);
    assert_eq!(hits[0].stable_chunk_id, "chunk-alerts");
    assert_eq!(hits[0].url, "https://www.site24x7.com/help/alerts.html");

    // Re-index embeds 0 and skips all 3.
    let calls_before = provider.call_count();
    let reindex = index_chunks(
        &conn,
        &provider,
        digest,
        &IndexOptions {
            batch_size: 2,
            force: false,
            dry_run: false,
        },
        &mut |_, _| {},
    )
    .expect("reindex");
    assert_eq!(provider.call_count(), calls_before);
    assert_eq!(reindex.pending, 0);
    assert_eq!(reindex.embedded, 0);
    assert_eq!(reindex.skipped, 3);

    // Edit one chunk on alerts_doc while keeping the first chunk identical -> re-embeds only 1.
    let (kept_rec, kept_hash) = make_chunk(
        0,
        "Alert Settings > Thresholds",
        "Configure alert notification thresholds and escalation policies for monitors.",
        "chunk-alerts",
    );
    let (edited_rec, edited_hash) = make_chunk(
        1,
        "Alert Settings > Quiet Hours",
        "Configure recurring maintenance windows and SMS suppression schedules.",
        "chunk-quiet-v2",
    );
    replace_chunks(
        &conn,
        alerts_doc,
        &[
            ChunkRecord {
                chunk_hash: &kept_hash,
                ..kept_rec
            },
            ChunkRecord {
                chunk_hash: &edited_hash,
                ..edited_rec
            },
        ],
    )
    .expect("replace edited");

    let calls_before_edit = provider.call_count();
    let after_edit = index_chunks(
        &conn,
        &provider,
        digest,
        &IndexOptions {
            batch_size: 16,
            force: false,
            dry_run: false,
        },
        &mut |_, _| {},
    )
    .expect("index after edit");
    assert_eq!(provider.call_count(), calls_before_edit + 1);
    assert_eq!(after_edit.pending, 1);
    assert_eq!(after_edit.embedded, 1);
    assert_eq!(after_edit.skipped, 2);
}

#[test]
fn batch_failures_account_for_invalid_inputs_batch_errors_and_unreachable() {
    let conn = open_in_memory().expect("open memory db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    let long_body = "x".repeat(2500);
    seed_doc(
        &conn,
        run_id,
        "https://www.site24x7.com/help/failures.html",
        "Failures",
        &[
            (0, "Failures", "Valid first chunk about monitors.", "c-ok-1"),
            (1, "Failures", long_body.as_str(), "c-too-long"),
            (2, "Failures", "Valid third chunk about alerts.", "c-ok-3"),
            (3, "Failures", "Valid fourth chunk about logs.", "c-ok-4"),
        ],
    );

    // Batch 1 (c-ok-1, c-too-long): c-too-long preflight-fails, c-ok-1 embeds.
    // Batch 2 (c-ok-3, c-ok-4): fails with InvalidResponse -> 2 failed, continues.
    let provider = FakeProvider::with_outcomes(vec![
        Ok(()),
        Err(EmbedError::Ollama(OllamaError::InvalidResponse(
            "bad json".to_owned(),
        ))),
    ]);

    let report = index_chunks(
        &conn,
        &provider,
        Some("sha256:d1"),
        &IndexOptions {
            batch_size: 2,
            force: false,
            dry_run: false,
        },
        &mut |_, _| {},
    )
    .expect("non-unreachable failures return report");

    assert_eq!(report.active_chunks, 4);
    assert_eq!(report.pending, 4);
    assert_eq!(report.embedded, 1);
    assert_eq!(report.failed, 3);
    assert_eq!(report.coverage_current, 1);

    // Next: batch 1 (c-too-long preflight-failed, c-ok-3 ok) persists c-ok-3,
    // then batch 2 (c-ok-4) fails with Unreachable -> stops and returns Err, keeping c-ok-3 saved!
    let provider_unreachable = FakeProvider::with_outcomes(vec![
        Ok(()),
        Err(EmbedError::Ollama(OllamaError::Unreachable(
            "connection refused".to_owned(),
        ))),
    ]);
    let err = index_chunks(
        &conn,
        &provider_unreachable,
        Some("sha256:d1"),
        &IndexOptions {
            batch_size: 2,
            force: false,
            dry_run: false,
        },
        &mut |_, _| {},
    )
    .expect_err("unreachable must stop and return error");
    assert!(matches!(
        err,
        EmbedError::Ollama(OllamaError::Unreachable(_))
    ));

    let saved = load_vectors(&conn, "nomic-embed-text").expect("load saved");
    let ids: Vec<&str> = saved.iter().map(|v| v.stable_chunk_id.as_str()).collect();
    assert_eq!(ids, vec!["c-ok-1", "c-ok-3"]);
}

#[test]
fn search_respects_tie_order_threshold_top_k_and_dimension_mismatch() {
    let conn = open_in_memory().expect("open memory db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    seed_doc(
        &conn,
        run_id,
        "https://www.site24x7.com/help/ties.html",
        "Ties",
        &[
            (0, "Ties", "Identical vector zeta", "chunk-z"),
            (1, "Ties", "Identical vector alpha", "chunk-a"),
            (2, "Ties", "Identical vector beta", "chunk-b"),
        ],
    );

    let provider = FakeProvider::with_fixed_vector(vec![1.0, 0.0, 0.0, 0.0]);
    index_chunks(
        &conn,
        &provider,
        Some("sha256:d1"),
        &IndexOptions {
            batch_size: 10,
            force: false,
            dry_run: false,
        },
        &mut |_, _| {},
    )
    .expect("index ties");

    // Inject a different vector with score ~0.6 for chunk-z, and mismatched dims for another row?
    // Keep chunk-a and chunk-b tied at 1.0, and test tie order + top_k=2.
    let top2 = search_chunks(&conn, &provider, "anything", 2, None).expect("top 2");
    assert_eq!(top2.len(), 2);
    assert_eq!(top2[0].rank, 1);
    assert_eq!(top2[0].stable_chunk_id, "chunk-a");
    assert_eq!(top2[1].rank, 2);
    assert_eq!(top2[1].stable_chunk_id, "chunk-b");

    // Update chunk-z to orthogonal vector (score 0.0) and chunk-a to mismatched dims (2 vs 4).
    conn.execute(
        "UPDATE chunk_embeddings
         SET vector_data = X'000000000000803F0000000000000000'
         WHERE stable_chunk_id = 'chunk-z'",
        [],
    )
    .expect("orthogonal z");
    conn.execute(
        "UPDATE chunk_embeddings
         SET dimensions = 2, vector_data = X'0000803F00000000'
         WHERE stable_chunk_id = 'chunk-a'",
        [],
    )
    .expect("mismatched dims a");

    // Threshold 0.5 keeps chunk-b (1.0), drops chunk-z (0.0), and skips chunk-a (dim mismatch).
    let filtered = search_chunks(&conn, &provider, "anything", 5, Some(0.5)).expect("filtered");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].stable_chunk_id, "chunk-b");
    assert!((filtered[0].score - 1.0).abs() < 1e-6);

    // Threshold 1.1 filters everything out.
    let empty = search_chunks(&conn, &provider, "anything", 5, Some(1.1)).expect("empty");
    assert!(empty.is_empty());
}
