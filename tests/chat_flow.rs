//! Offline unit/integration tests for `s247::services::chat`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Cursor};

use rusqlite::Connection;
use s247::crawler::chunk::embedding_input;
use s247::hashing::sha256_hex;
use s247::ollama::OllamaError;
use s247::ollama::chat::{ChatOutcome, ChatRequest};
use s247::output::OutputMode;
use s247::rag::answer::ChatBackend;
use s247::retrieval::embedder::{EmbedError, EmbeddingProvider};
use s247::services::chat::{ChatParams, run_with_backends};
use s247::storage::documents::{
    ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
};
use s247::storage::embeddings::{EmbeddingRow, pending_chunks, upsert_embeddings};
use s247::storage::open;
use s247::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

const TEST_MODEL: &str = "nomic-embed-text";

struct FakeEmbedder {
    query_vec: Vec<f32>,
}

impl FakeEmbedder {
    fn new(query_vec: Vec<f32>) -> Self {
        Self { query_vec }
    }
}

impl EmbeddingProvider for FakeEmbedder {
    fn model_name(&self) -> &str {
        TEST_MODEL
    }

    fn embed_documents(&self, _texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(Vec::new())
    }

    fn embed_query(&self, _text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(self.query_vec.clone())
    }
}

#[derive(Clone)]
enum TurnScript {
    Ok(Vec<String>),
    ErrAfter {
        deltas: Vec<String>,
        message: String,
    },
}

struct ScriptedChatBackend {
    recorded: RefCell<Vec<ChatRequest>>,
    scripts: RefCell<Vec<TurnScript>>,
}

impl ScriptedChatBackend {
    fn from_scripts(scripts: Vec<TurnScript>) -> Self {
        Self {
            recorded: RefCell::new(Vec::new()),
            scripts: RefCell::new(scripts),
        }
    }

    fn ok(deltas: &[&str]) -> Self {
        Self::from_scripts(vec![TurnScript::Ok(
            deltas.iter().map(|s| (*s).to_owned()).collect(),
        )])
    }

    fn calls(&self) -> Vec<ChatRequest> {
        self.recorded.borrow().clone()
    }
}

impl ChatBackend for ScriptedChatBackend {
    fn chat_stream(
        &self,
        req: &ChatRequest,
        on_delta: &mut dyn FnMut(&str) -> io::Result<()>,
    ) -> Result<ChatOutcome, OllamaError> {
        let idx = self.recorded.borrow().len();
        self.recorded.borrow_mut().push(req.clone());
        let scripts = self.scripts.borrow();
        let script = scripts
            .get(idx)
            .unwrap_or_else(|| scripts.last().expect("at least one script"));

        match script {
            TurnScript::Ok(deltas) => {
                for delta in deltas {
                    on_delta(delta).map_err(OllamaError::Output)?;
                }
                Ok(ChatOutcome {
                    eval_count: Some(10),
                    eval_duration: Some(25),
                    done_reason: Some("stop".to_owned()),
                })
            }
            TurnScript::ErrAfter { deltas, message } => {
                for delta in deltas {
                    on_delta(delta).map_err(OllamaError::Output)?;
                }
                Err(OllamaError::Server(message.clone()))
            }
        }
    }
}

fn seed_db() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().expect("tempdir");
    let conn = open(dir.path().join("s247.db")).expect("open db");
    let run_id =
        start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false).expect("start_run");

    let pages = [
        (
            "https://www.site24x7.com/help/admin/configuration-profiles/alert-settings.html",
            "Alert settings",
            "Admin > Configuration profiles > Alert settings",
            "Configure alert thresholds and escalation delays for monitors.",
            "chunk-1",
            vec![1.0, 0.0, 0.0],
        ),
        (
            "https://www.site24x7.com/help/admin/notification-profiles.html",
            "Notification profiles",
            "Notification profiles",
            "Set up notification profiles to receive email or SMS alerts.",
            "chunk-2",
            vec![0.8, 0.6, 0.0],
        ),
    ];

    let mut vectors_by_id = HashMap::new();
    for (url, title, section_path, content, stable_id, vec) in &pages {
        vectors_by_id.insert(*stable_id, vec.clone());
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
        let hash = sha256_hex(embedding_input(section_path, content).as_bytes());
        replace_chunks(
            &conn,
            doc_id,
            &[ChunkRecord {
                index: 0,
                heading: Some(title),
                section_path,
                content,
                char_count: u32::try_from(content.chars().count()).expect("chars"),
                token_estimate: u32::try_from(content.chars().count().div_ceil(4)).expect("tok"),
                chunk_hash: &hash,
                stable_chunk_id: stable_id,
            }],
        )
        .expect("replace_chunks");
    }

    let pending = pending_chunks(&conn, TEST_MODEL, None, true).expect("pending");
    let rows: Vec<EmbeddingRow<'_>> = pending
        .iter()
        .map(|p| EmbeddingRow {
            chunk_id: p.chunk_id,
            stable_chunk_id: &p.stable_chunk_id,
            chunk_hash: &p.chunk_hash,
            model_name: TEST_MODEL,
            model_digest: Some("sha256:test"),
            vector: vectors_by_id
                .get(p.stable_chunk_id.as_str())
                .expect("vector"),
        })
        .collect();
    upsert_embeddings(&conn, &rows).expect("upsert embeddings");
    finish_run(
        &conn,
        run_id,
        RunStatus::Completed,
        &RunCounters::default(),
        None,
    )
    .expect("finish_run");

    (dir, conn)
}

fn default_params(output_mode: OutputMode, interactive: bool) -> ChatParams<'static> {
    ChatParams {
        chat_model: "llama3.2",
        configured_top_k: 5,
        min_score: 0.5,
        output_mode,
        interactive,
    }
}

#[test]
fn two_questions_plus_exit_give_two_answers_and_stay_stateless() {
    let (_dir, conn) = seed_db();
    let embedder = FakeEmbedder::new(vec![1.0, 0.0, 0.0]);
    let chat = ScriptedChatBackend::from_scripts(vec![
        TurnScript::Ok(vec!["First answer [1].\n".to_owned()]),
        TurnScript::Ok(vec!["Second answer [2].\n".to_owned()]),
    ]);
    let mut input = Cursor::new(b"\nHow do alerts work?\n   \nWhat about notifications?\n/exit\n");
    let mut out = Vec::new();
    let mut err = Vec::new();

    run_with_backends(
        &conn,
        &embedder,
        &chat,
        &default_params(OutputMode::Human, true),
        &mut input,
        &mut out,
        &mut err,
    )
    .expect("chat ok");

    assert!(err.is_empty());
    let stdout = String::from_utf8(out).expect("utf8");
    assert!(stdout.starts_with(
        "S247 chat — ask about the Site24x7 docs. Type /help for commands, /exit to quit.\n\n"
    ));
    assert!(stdout.contains("s247> "));
    assert!(stdout.contains("First answer [1].\n"));
    assert!(stdout.contains("Second answer [2].\n"));
    assert_eq!(stdout.matches("S247 — Documentation Assistant").count(), 2);

    // Stateless: each call sends only system + current user message.
    let calls = chat.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].messages.len(), 2);
    assert_eq!(calls[1].messages.len(), 2);
    assert!(!calls[1].messages[1].content.contains("First answer"));
}

#[test]
fn explain_command_uses_explain_prompt() {
    let (_dir, conn) = seed_db();
    let embedder = FakeEmbedder::new(vec![1.0, 0.0, 0.0]);
    let chat = ScriptedChatBackend::ok(&["Alert settings explanation [1].\n"]);
    let mut input = Cursor::new(b"/explain Alert settings\n/quit\n");
    let mut out = Vec::new();
    let mut err = Vec::new();

    run_with_backends(
        &conn,
        &embedder,
        &chat,
        &default_params(OutputMode::Human, false),
        &mut input,
        &mut out,
        &mut err,
    )
    .expect("chat explain ok");

    assert!(err.is_empty());
    let stdout = String::from_utf8(out).expect("utf8");
    assert!(!stdout.contains("s247> "));
    assert!(stdout.contains("Alert settings explanation [1].\n"));

    let calls = chat.calls();
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0].messages[0]
            .content
            .contains("8. Explain the feature")
    );
    assert!(
        calls[0].messages[1]
            .content
            .ends_with("\n\nFeature to explain: Alert settings")
    );
}

#[test]
fn help_and_unknown_commands_behave_as_specified() {
    let (_dir, conn) = seed_db();
    let embedder = FakeEmbedder::new(vec![1.0, 0.0, 0.0]);
    let chat = ScriptedChatBackend::ok(&["unused"]);
    let mut input = Cursor::new(b"/help\n/bogus\n/exit\n");
    let mut out = Vec::new();
    let mut err = Vec::new();

    run_with_backends(
        &conn,
        &embedder,
        &chat,
        &default_params(OutputMode::Human, false),
        &mut input,
        &mut out,
        &mut err,
    )
    .expect("chat commands ok");

    assert!(err.is_empty());
    assert!(chat.calls().is_empty());
    let stdout = String::from_utf8(out).expect("utf8");
    assert!(stdout.contains("/help"));
    assert!(stdout.contains("/explain <topic>"));
    assert!(stdout.contains("/exit"));
    assert!(stdout.contains("no memory of earlier turns"));
    assert!(stdout.contains("Unknown command. Type /help.\n"));
}

#[test]
fn turn_error_prints_to_stderr_and_continues_to_next_turn() {
    let (_dir, conn) = seed_db();
    let embedder = FakeEmbedder::new(vec![1.0, 0.0, 0.0]);
    let chat = ScriptedChatBackend::from_scripts(vec![
        TurnScript::ErrAfter {
            deltas: vec!["Partial [1].\n".to_owned()],
            message: "connection dropped".to_owned(),
        },
        TurnScript::Ok(vec!["Recovered answer [1].\n".to_owned()]),
    ]);
    let mut input = Cursor::new(b"First question?\nSecond question?\n/exit\n");
    let mut out = Vec::new();
    let mut err = Vec::new();

    run_with_backends(
        &conn,
        &embedder,
        &chat,
        &default_params(OutputMode::Human, false),
        &mut input,
        &mut out,
        &mut err,
    )
    .expect("chat continues after error");

    let stderr = String::from_utf8(err).expect("utf8");
    assert!(stderr.starts_with("error: "));
    assert!(stderr.contains("connection dropped"));

    let stdout = String::from_utf8(out).expect("utf8");
    assert!(stdout.contains("Recovered answer [1].\n"));
    assert_eq!(chat.calls().len(), 2);
}

#[test]
fn ndjson_mode_emits_one_compact_json_line_per_question_and_error() {
    let (_dir, conn) = seed_db();
    let embedder = FakeEmbedder::new(vec![1.0, 0.0, 0.0]);
    let chat = ScriptedChatBackend::from_scripts(vec![
        TurnScript::Ok(vec!["Answer one [1].\n".to_owned()]),
        TurnScript::ErrAfter {
            deltas: vec![],
            message: "stream aborted".to_owned(),
        },
        TurnScript::Ok(vec!["Explained [1].\n".to_owned()]),
    ]);
    let mut input = Cursor::new(b"First?\nSecond?\n/explain Alert settings\n/exit\n");
    let mut out = Vec::new();
    let mut err = Vec::new();

    run_with_backends(
        &conn,
        &embedder,
        &chat,
        &default_params(OutputMode::Json, true),
        &mut input,
        &mut out,
        &mut err,
    )
    .expect("ndjson chat ok");

    assert!(err.is_empty());
    let stdout = String::from_utf8(out).expect("utf8");
    assert!(!stdout.contains("S247 chat"));
    assert!(!stdout.contains("s247> "));

    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "expected 3 NDJSON lines, got:\n{stdout}");

    let v0: serde_json::Value = serde_json::from_str(lines[0]).expect("line 0 json");
    assert_eq!(v0["question"], "First?");
    assert_eq!(v0["mode"], "ask");
    assert_eq!(v0["answer"], "Answer one [1].");

    let v1: serde_json::Value = serde_json::from_str(lines[1]).expect("line 1 json");
    assert_eq!(v1["error"]["kind"], "ollama");
    assert!(
        v1["error"]["message"]
            .as_str()
            .expect("msg")
            .contains("stream aborted")
    );

    let v2: serde_json::Value = serde_json::from_str(lines[2]).expect("line 2 json");
    assert_eq!(v2["question"], "Alert settings");
    assert_eq!(v2["mode"], "explain");
    assert_eq!(v2["answer"], "Explained [1].");
}
