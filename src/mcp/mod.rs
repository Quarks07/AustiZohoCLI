use std::io::{self, BufRead, Write};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::ConfigReport;
use crate::env::EnvSnapshot;
use crate::error::AppError;
use crate::output;
use crate::retrieval::search::RetrievalMode;
use crate::services::{runtime, search, status};
use crate::storage::{documents, embeddings};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    #[serde(default)]
    jsonrpc: Option<String>,
    #[serde(default)]
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Option<Value>,
}

/// Runs the `s247 mcp` stdio JSON-RPC 2.0 server against stdin and stdout.
pub fn run(report: &ConfigReport, env: &EnvSnapshot) -> Result<(), AppError> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    run_with_io(report, env, &mut stdin, &mut stdout)
}

/// Runs the MCP stdio loop over injected streams for deterministic offline testing.
pub fn run_with_io(
    report: &ConfigReport,
    env: &EnvSnapshot,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<(), AppError> {
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(err) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {
                        "code": -32700,
                        "message": format!("Parse error: {err}")
                    }
                });
                if !write_rpc_line(out, &err_resp)? {
                    return Ok(());
                }
                continue;
            }
        };

        if req.jsonrpc.as_deref() != Some("2.0") {
            if let Some(id) = req.id {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {
                        "code": -32600,
                        "message": "Invalid Request: jsonrpc must be \"2.0\""
                    }
                });
                if !write_rpc_line(out, &err_resp)? {
                    return Ok(());
                }
            }
            continue;
        }

        let Some(id) = req.id else {
            // JSON-RPC notification (e.g. `notifications/initialized`): never respond.
            tracing::debug!(method = %req.method, "received MCP notification");
            continue;
        };

        let response = match req.method.as_str() {
            "initialize" => handle_initialize(id, req.params.as_ref()),
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => handle_tools_list(id),
            "tools/call" => handle_tools_call(id, req.params.as_ref(), report, env),
            other => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {other}")
                }
            }),
        };

        if !write_rpc_line(out, &response)? {
            return Ok(());
        }
    }

    Ok(())
}

fn handle_initialize(id: Value, params: Option<&Value>) -> Value {
    let client_version = params
        .and_then(|p| p.get("protocolVersion"))
        .and_then(Value::as_str)
        .filter(|v| v.starts_with("2024-") || v.starts_with("2025-") || v.starts_with("2026-"))
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);

    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": client_version,
            "capabilities": {
                "tools": {
                    "listChanged": false
                }
            },
            "serverInfo": {
                "name": "s247",
                "version": env!("CARGO_PKG_VERSION")
            }
        }
    })
}

fn handle_tools_list(id: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "tools": [
                {
                    "name": "s247_search",
                    "description": "Search locally stored Site24x7 documentation. Uses local Ollama vector search when available, or falls back seamlessly to SQLite FTS5 keyword search with zero local AI models running.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "query": {
                                "type": "string",
                                "description": "Search query text"
                            },
                            "top_k": {
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 50,
                                "description": "Maximum number of documentation chunks to return (1..50)"
                            }
                        },
                        "required": ["query"]
                    }
                },
                {
                    "name": "s247_get_doc",
                    "description": "Retrieve a full locally stored Site24x7 documentation page and its metadata by numeric document ID.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "id": {
                                "type": "integer",
                                "minimum": 1,
                                "description": "Numeric document ID"
                            }
                        },
                        "required": ["id"]
                    }
                },
                {
                    "name": "s247_status",
                    "description": "Report S247 knowledge base health, document and embedding coverage, Ollama/Claude readiness, and active retrieval mode.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {}
                    }
                }
            ]
        }
    })
}

fn handle_tools_call(
    id: Value,
    params: Option<&Value>,
    report: &ConfigReport,
    env: &EnvSnapshot,
) -> Value {
    let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32602,
                "message": "Invalid params: missing tool name"
            }
        });
    };

    let args = params
        .and_then(|p| p.get("arguments"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    let tool_result = match name {
        "s247_search" => call_search(report, &args),
        "s247_get_doc" => call_get_doc(report, &args),
        "s247_status" => call_status(report, env),
        other => {
            return json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {
                    "code": -32602,
                    "message": format!("Unknown tool: {other}")
                }
            });
        }
    };

    match tool_result {
        Ok(payload) => {
            let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".to_owned());
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{
                        "type": "text",
                        "text": text
                    }],
                    "isError": false
                }
            })
        }
        Err(message) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{
                    "type": "text",
                    "text": message
                }],
                "isError": true
            }
        }),
    }
}

fn call_search(report: &ConfigReport, args: &Value) -> Result<Value, String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "argument `query` must be a non-empty string".to_owned())?;

    let top_k = match args.get("top_k") {
        None | Some(Value::Null) => report.config.retrieval.top_k.clamp(1, 50) as usize,
        Some(val) => {
            let n = val
                .as_u64()
                .ok_or_else(|| "argument `top_k` must be an integer between 1 and 50".to_owned())?;
            if !(1..=50).contains(&n) {
                return Err("argument `top_k` must be between 1 and 50".to_owned());
            }
            n as usize
        }
    };

    let conn = runtime::open_read(report)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| runtime::NO_DATABASE_HINT.to_owned())?;

    let model = &report.config.ollama.embedding_model;
    let cov = embeddings::coverage(&conn, model, None).map_err(|e| e.to_string())?;
    if cov.active_chunks == 0 {
        return Err(
            "No active documentation chunks stored yet. Run `s247 update` first.".to_owned(),
        );
    }

    let outcome =
        search::retrieve_with_fallback(&conn, report, cov.current > 0, query, top_k, None, true)
            .map_err(|e| e.to_string())?;

    let result_model = match outcome.mode {
        RetrievalMode::Semantic => model.as_str(),
        RetrievalMode::Fts5 => "fts5",
    };

    let results: Vec<Value> = outcome
        .hits
        .into_iter()
        .map(|hit| {
            json!({
                "rank": hit.rank,
                "score": hit.score,
                "document_id": hit.document_id,
                "chunk_id": hit.chunk_id,
                "stable_chunk_id": hit.stable_chunk_id,
                "title": hit.title,
                "section_path": hit.section_path,
                "url": hit.url,
                "content": hit.content,
            })
        })
        .collect();

    Ok(json!({
        "query": query,
        "retrieval_mode": outcome.mode,
        "model": result_model,
        "top_k": top_k,
        "results": results,
    }))
}

fn call_get_doc(report: &ConfigReport, args: &Value) -> Result<Value, String> {
    let id = args
        .get("id")
        .and_then(Value::as_i64)
        .filter(|id| *id >= 1)
        .ok_or_else(|| "argument `id` must be an integer >= 1".to_owned())?;

    let conn = runtime::open_read(report)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| runtime::NO_DATABASE_HINT.to_owned())?;

    let doc = documents::get_document(&conn, id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("document {id} not found"))?;

    let chunks: Vec<Value> = doc
        .chunks
        .into_iter()
        .map(|c| {
            json!({
                "index": c.index,
                "section_path": c.section_path,
                "char_count": c.char_count,
                "stable_chunk_id": c.stable_chunk_id,
            })
        })
        .collect();

    Ok(json!({
        "id": doc.summary.id,
        "title": doc.summary.title,
        "canonical_url": doc.summary.canonical_url,
        "status": doc.summary.status.as_str(),
        "status_reason": doc.summary.status_reason.map(|r| r.as_str()),
        "chunk_count": doc.summary.chunk_count,
        "last_fetched_at": doc.summary.last_fetched_at,
        "description": doc.description,
        "breadcrumbs": doc.breadcrumbs,
        "char_count": doc.char_count,
        "clean_text": doc.clean_text,
        "http_status": doc.http_status,
        "chunks": chunks,
    }))
}

fn call_status(report: &ConfigReport, env: &EnvSnapshot) -> Result<Value, String> {
    let rep = status::collect_status_with_env(report, env);
    serde_json::to_value(rep).map_err(|e| e.to_string())
}

fn write_rpc_line(out: &mut dyn Write, value: &Value) -> Result<bool, AppError> {
    match output::write_json(out, value) {
        Ok(()) => Ok(true),
        Err(err) if output::is_broken_pipe(&err) => Ok(false),
        Err(err) => Err(AppError::Io(err)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::Value;
    use tempfile::tempdir;

    use super::run_with_io;
    use crate::config::{CliConfigOverrides, load_with};
    use crate::crawler::chunk::embedding_input;
    use crate::env::EnvSnapshot;
    use crate::hashing::sha256_hex;
    use crate::storage::documents::{
        ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
    };
    use crate::storage::open;
    use crate::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

    #[test]
    fn mcp_lifecycle_and_zero_ollama_fts5_tools_work_offline() {
        let dir = tempdir().expect("tempdir");
        let cfg_dir = dir.path().join("cfg");
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir");

        let conn = open(data_dir.join("s247.db")).expect("open db");
        let run_id = start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false)
            .expect("start run");
        let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
            &conn,
            &PageRecord {
                canonical_url: "https://www.site24x7.com/help/admin/ssh-install.html",
                title: "Remote SSH Agent Install",
                description: Some("Install agent via SSH"),
                breadcrumbs: Some("Admin > Remote SSH"),
                clean_text: "Install the Site24x7 Linux agent remotely over SSH using servers.txt.",
                raw_sha256: "raw",
                clean_sha256: "clean",
                http_status: 200,
                etag: None,
                last_modified: None,
            },
            run_id,
        )
        .expect("upsert") else {
            panic!("expected insert");
        };
        let content = "Install the Site24x7 Linux agent remotely over SSH using servers.txt.";
        let hash = sha256_hex(embedding_input("Admin > Remote SSH", content).as_bytes());
        replace_chunks(
            &conn,
            doc_id,
            &[ChunkRecord {
                index: 0,
                heading: Some("Remote SSH Agent Install"),
                section_path: "Admin > Remote SSH",
                content,
                char_count: u32::try_from(content.chars().count()).expect("len"),
                token_estimate: 14,
                chunk_hash: &hash,
                stable_chunk_id: "ssh-1",
            }],
        )
        .expect("chunks");
        finish_run(
            &conn,
            run_id,
            RunStatus::Completed,
            &RunCounters::default(),
            None,
        )
        .expect("finish");
        drop(conn);

        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", data_dir.to_str().expect("utf8")),
            ("S247_OLLAMA_URL", "http://127.0.0.1:9"),
            ("S247_CLAUDE_CMD", "__missing_claude__"),
        ]);
        let report =
            load_with(&CliConfigOverrides::default(), &env, None, dir.path()).expect("load config");

        let requests = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"claude-code","version":"1.0"}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"s247_search","arguments":{"query":"Linux agent SSH","top_k":3}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"s247_get_doc","arguments":{"id":1}}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"s247_status","arguments":{}}}"#,
            "\n"
        );
        let mut input = Cursor::new(requests.as_bytes());
        let mut out = Vec::new();
        run_with_io(&report, &env, &mut input, &mut out).expect("mcp run");

        let stdout = String::from_utf8(out).expect("utf8");
        let lines: Vec<&str> = stdout.lines().collect();
        // Notification must not produce a response line: 5 requests -> 5 responses.
        assert_eq!(lines.len(), 5, "got:\n{stdout}");

        let init: Value = serde_json::from_str(lines[0]).expect("init");
        assert_eq!(init["id"], 1);
        assert_eq!(init["result"]["serverInfo"]["name"], "s247");

        let list: Value = serde_json::from_str(lines[1]).expect("list");
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|t| t["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["s247_search", "s247_get_doc", "s247_status"]);

        let search_resp: Value = serde_json::from_str(lines[2]).expect("search");
        assert_eq!(search_resp["result"]["isError"], false);
        let search_payload: Value = serde_json::from_str(
            search_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("payload");
        assert_eq!(search_payload["retrieval_mode"], "fts5");
        assert_eq!(search_payload["results"][0]["document_id"], doc_id);
        assert!(
            search_payload["results"][0]["url"]
                .as_str()
                .expect("url")
                .contains("ssh-install.html")
        );

        let doc_resp: Value = serde_json::from_str(lines[3]).expect("get_doc");
        let doc_payload: Value = serde_json::from_str(
            doc_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("doc payload");
        assert_eq!(doc_payload["title"], "Remote SSH Agent Install");
        assert!(
            doc_payload["clean_text"]
                .as_str()
                .expect("clean_text")
                .contains("servers.txt")
        );

        let status_resp: Value = serde_json::from_str(lines[4]).expect("status");
        let status_payload: Value = serde_json::from_str(
            status_resp["result"]["content"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("status payload");
        assert_eq!(status_payload["retrieval_mode"], "fts5");
        assert_eq!(status_payload["knowledge_base"]["documents"]["active"], 1);
    }
}
