use std::fmt::Write as _;

use rusqlite::Connection;
use serde::Serialize;

use crate::cli::SearchArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::ollama;
use crate::output::{self, OutputMode};
use crate::retrieval::embedder::{EmbedError, OllamaEmbedder};
use crate::retrieval::fts;
use crate::retrieval::search::{self, RetrievalMode, RetrievalOutcome, SearchHit};
use crate::services::runtime;
use crate::storage::embeddings;

const SNIPPET_MAX_CHARS: usize = 200;

#[derive(Serialize)]
struct SearchResponseJson<'a> {
    query: &'a str,
    model: &'a str,
    retrieval_mode: RetrievalMode,
    top_k: usize,
    threshold: Option<f64>,
    results: Vec<SearchHitJson<'a>>,
}

#[derive(Serialize)]
struct SearchHitJson<'a> {
    rank: usize,
    score: f64,
    document_id: i64,
    chunk_id: i64,
    stable_chunk_id: &'a str,
    title: &'a str,
    section_path: &'a str,
    url: &'a str,
    snippet: String,
}

/// Semantic search over embedded chunks (`s247 search`), falling back to SQLite FTS5 when Ollama is offline.
pub fn run(report: &ConfigReport, args: &SearchArgs, mode: OutputMode) -> Result<String, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        return Err(AppError::NotReady {
            message: runtime::NO_DATABASE_HINT.to_owned(),
        });
    };

    let model = &report.config.ollama.embedding_model;
    let cov = embeddings::coverage(&conn, model, None)?;
    if cov.active_chunks == 0 {
        return Err(AppError::NotReady {
            message: "No active documentation chunks stored yet. Run `s247 update` first."
                .to_owned(),
        });
    }

    let client = runtime::ollama_client(report)?;
    if cov.current == 0 {
        if let Ok(installed) = client.list_models()
            && ollama::has_model(&installed, model)
        {
            return Err(AppError::NotReady {
                message: format!("No embeddings for model `{model}` yet. Run `s247 index` first."),
            });
        }
        tracing::debug!(
            model = %model,
            "no embeddings and Ollama embedding model unavailable; using SQLite FTS5 fallback"
        );
    }

    let top_k = args
        .top_k
        .unwrap_or(report.config.retrieval.top_k)
        .clamp(1, 50) as usize;
    let threshold = args.threshold;

    let outcome = retrieve_with_fallback(
        &conn,
        report,
        cov.current > 0,
        &args.query,
        top_k,
        threshold,
        true,
    )?;
    let (result_model, source_label) = match outcome.mode {
        RetrievalMode::Semantic => (model.as_str(), format!("model {model}")),
        RetrievalMode::Fts5 => ("fts5", "fts5 keyword fallback".to_owned()),
    };

    match mode {
        OutputMode::Human => Ok(render_human(
            &args.query,
            &source_label,
            threshold,
            &outcome.hits,
        )),
        OutputMode::Json => {
            let payload = SearchResponseJson {
                query: &args.query,
                model: result_model,
                retrieval_mode: outcome.mode,
                top_k,
                threshold,
                results: outcome
                    .hits
                    .iter()
                    .map(|hit| SearchHitJson {
                        rank: hit.rank,
                        score: hit.score,
                        document_id: hit.document_id,
                        chunk_id: hit.chunk_id,
                        stable_chunk_id: &hit.stable_chunk_id,
                        title: &hit.title,
                        section_path: &hit.section_path,
                        url: &hit.url,
                        snippet: make_snippet(&hit.content, SNIPPET_MAX_CHARS),
                    })
                    .collect(),
            };
            Ok(output::render_json(&payload)?)
        }
    }
}

/// Searches via Ollama embeddings when available, falling back seamlessly to SQLite FTS5.
pub(crate) fn retrieve_with_fallback(
    conn: &Connection,
    report: &ConfigReport,
    has_embeddings: bool,
    query: &str,
    top_k: usize,
    threshold: Option<f64>,
    allow_single_term_or: bool,
) -> Result<RetrievalOutcome, AppError> {
    if has_embeddings {
        let model = &report.config.ollama.embedding_model;
        let client = runtime::ollama_client(report)?;
        let provider = OllamaEmbedder::new(client, model.as_str());
        match search::search_chunks(conn, &provider, query, top_k, threshold) {
            Ok(hits) => {
                return Ok(RetrievalOutcome {
                    mode: RetrievalMode::Semantic,
                    hits,
                });
            }
            Err(EmbedError::Ollama(err)) => {
                tracing::debug!(
                    error = %err,
                    "Ollama embedding unavailable; falling back to SQLite FTS5"
                );
            }
            Err(err) => return Err(AppError::Embed(err)),
        }
    }

    let hits = fts::search_fts(conn, query, top_k, threshold, allow_single_term_or)?;
    Ok(RetrievalOutcome {
        mode: RetrievalMode::Fts5,
        hits,
    })
}

fn make_snippet(content: &str, max_chars: usize) -> String {
    let mut collapsed = String::new();
    for word in content.split_whitespace() {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }

    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }

    let limit = max_chars.saturating_sub(1);
    let cut_byte = collapsed
        .char_indices()
        .nth(limit)
        .map_or(collapsed.len(), |(idx, _)| idx);
    let prefix = collapsed[..cut_byte].trim_end();
    format!("{prefix}\u{2026}")
}

fn render_human(
    query: &str,
    source_label: &str,
    threshold: Option<f64>,
    hits: &[SearchHit],
) -> String {
    if hits.is_empty() {
        return if threshold.is_some() {
            "No matching documentation found. Try a lower --threshold.\n".to_owned()
        } else {
            "No matching documentation found.\n".to_owned()
        };
    }

    let mut out = String::new();
    let noun = if hits.len() == 1 { "result" } else { "results" };
    let _ = writeln!(
        out,
        "Search results for {:?} ({} {noun}, {source_label})\n",
        query,
        hits.len()
    );

    for (idx, hit) in hits.iter().enumerate() {
        match crate::rag::render::display_section(&hit.title, &hit.section_path) {
            Some(section) => {
                let _ = writeln!(
                    out,
                    "{}. [{:.3}] {} \u{2014} {}",
                    hit.rank, hit.score, hit.title, section
                );
            }
            None => {
                let _ = writeln!(out, "{}. [{:.3}] {}", hit.rank, hit.score, hit.title);
            }
        }
        let _ = writeln!(out, "   {}", hit.url);
        let _ = writeln!(out, "   {}", make_snippet(&hit.content, SNIPPET_MAX_CHARS));
        if idx + 1 < hits.len() {
            out.push('\n');
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{make_snippet, render_human};
    use crate::retrieval::search::SearchHit;

    #[test]
    fn snippet_collapses_whitespace_and_truncates_on_char_boundary() {
        assert_eq!(make_snippet("  hello\n\tworld  ", 200), "hello world");

        let unicode = "é".repeat(250);
        let cut = make_snippet(&unicode, 200);
        assert!(cut.ends_with('…'));
        assert_eq!(cut.chars().count(), 200);
    }

    #[test]
    fn render_human_uses_display_section_trimming() {
        let hits = vec![SearchHit {
            rank: 1,
            score: 0.912,
            document_id: 1,
            chunk_id: 1,
            stable_chunk_id: "c1".to_owned(),
            title: "How to install the Windows Full-stack agent".to_owned(),
            section_path: "How to install the Windows Full-stack agent > Installation steps"
                .to_owned(),
            url: "https://www.site24x7.com/help/server/windows-agent.html".to_owned(),
            content: "Run the installer.".to_owned(),
        }];

        let rendered = render_human("windows agent", "model nomic-embed-text", None, &hits);
        assert!(rendered.contains(
            "1. [0.912] How to install the Windows Full-stack agent — Installation steps\n"
        ));
    }
}
