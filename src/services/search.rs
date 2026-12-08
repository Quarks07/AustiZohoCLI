use std::fmt::Write as _;

use serde::Serialize;

use crate::cli::SearchArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::{self, OutputMode};
use crate::retrieval::embedder::OllamaEmbedder;
use crate::retrieval::search::{self, SearchHit};
use crate::services::runtime;
use crate::storage::embeddings;

const SNIPPET_MAX_CHARS: usize = 200;

#[derive(Serialize)]
struct SearchResponseJson<'a> {
    query: &'a str,
    model: &'a str,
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

/// Semantic search over embedded chunks (`s247 search`). Never calls the LLM.
pub fn run(report: &ConfigReport, args: &SearchArgs, mode: OutputMode) -> Result<String, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        return Err(AppError::NotReady {
            message: runtime::NO_DATABASE_HINT.to_owned(),
        });
    };

    let model = &report.config.ollama.embedding_model;
    let cov = embeddings::coverage(&conn, model, None)?;
    if cov.current == 0 {
        return Err(AppError::NotReady {
            message: format!("No embeddings for model `{model}` yet. Run `s247 index` first."),
        });
    }

    let top_k = args
        .top_k
        .unwrap_or(report.config.retrieval.top_k)
        .clamp(1, 50) as usize;
    let threshold = args.threshold;

    let client = runtime::ollama_client(report)?;
    let provider = OllamaEmbedder::new(client, model.as_str());
    let hits = search::search_chunks(&conn, &provider, &args.query, top_k, threshold)?;

    match mode {
        OutputMode::Human => Ok(render_human(&args.query, model, threshold, &hits)),
        OutputMode::Json => {
            let payload = SearchResponseJson {
                query: &args.query,
                model,
                top_k,
                threshold,
                results: hits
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

fn render_human(query: &str, model: &str, threshold: Option<f64>, hits: &[SearchHit]) -> String {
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
        "Search results for {:?} ({} {noun}, model {model})\n",
        query,
        hits.len()
    );

    for (idx, hit) in hits.iter().enumerate() {
        if hit.section_path == hit.title || hit.section_path.is_empty() {
            let _ = writeln!(out, "{}. [{:.3}] {}", hit.rank, hit.score, hit.title);
        } else {
            let _ = writeln!(
                out,
                "{}. [{:.3}] {} \u{2014} {}",
                hit.rank, hit.score, hit.title, hit.section_path
            );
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
    use super::make_snippet;

    #[test]
    fn snippet_collapses_whitespace_and_truncates_on_char_boundary() {
        assert_eq!(make_snippet("  hello\n\tworld  ", 200), "hello world");

        let unicode = "é".repeat(250);
        let cut = make_snippet(&unicode, 200);
        assert!(cut.ends_with('…'));
        assert_eq!(cut.chars().count(), 200);
    }
}
