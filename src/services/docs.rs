use std::fmt::Write as _;
use std::io::Write as _;

use serde::Serialize;

use crate::cli::{DocStatusArg, DocsListArgs, DocsShowArgs};
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::output::{self, OutputMode};
use crate::services::runtime;
use crate::storage::documents::{
    self, DocumentDetail, DocumentStatus, DocumentSummary, StatusCounts,
};

const TITLE_TRUNCATE_CHARS: usize = 60;
const CONTENT_PREVIEW_CHARS: usize = 1500;

#[derive(Serialize)]
struct DocsListNoDbJson {
    documents: Vec<DocsListItemJson>,
    total: u64,
    database: &'static str,
}

#[derive(Serialize)]
struct DocsListItemJson {
    id: i64,
    title: String,
    url: String,
    status: &'static str,
    status_reason: Option<&'static str>,
    chunk_count: u32,
    last_fetched_at: String,
}

#[derive(Serialize)]
struct DocsCountsJson {
    active: u64,
    missing: u64,
    disallowed: u64,
    active_chunks: u64,
}

#[derive(Serialize)]
struct DocsListJson {
    documents: Vec<DocsListItemJson>,
    total: u64,
    counts: DocsCountsJson,
}

#[derive(Serialize)]
struct DocsShowChunkJson<'a> {
    index: u32,
    section_path: &'a str,
    char_count: u32,
    stable_chunk_id: &'a str,
}

#[derive(Serialize)]
struct DocsShowJson<'a> {
    id: i64,
    title: &'a str,
    canonical_url: &'a str,
    status: &'static str,
    status_reason: Option<&'static str>,
    chunk_count: u32,
    last_fetched_at: &'a str,
    description: Option<&'a str>,
    breadcrumbs: Option<&'a str>,
    char_count: u32,
    clean_text: &'a str,
    http_status: u16,
    etag: Option<&'a str>,
    last_modified: Option<&'a str>,
    first_seen_at: &'a str,
    last_changed_at: &'a str,
    chunks: Vec<DocsShowChunkJson<'a>>,
}

/// Lists stored documents (`s247 docs list`).
pub fn list(
    report: &ConfigReport,
    args: &DocsListArgs,
    mode: OutputMode,
) -> Result<String, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        return match mode {
            OutputMode::Human => Ok(format!("{}\n", runtime::NO_DATABASE_HINT)),
            OutputMode::Json => Ok(output::render_json(&DocsListNoDbJson {
                documents: Vec::new(),
                total: 0,
                database: "not_created",
            })?),
        };
    };

    let status_filter = args.status.map(|s| match s {
        DocStatusArg::Active => DocumentStatus::Active,
        DocStatusArg::Missing => DocumentStatus::Missing,
        DocStatusArg::Disallowed => DocumentStatus::Disallowed,
    });

    let docs = documents::list_documents(&conn, status_filter, args.limit)?;
    let counts = documents::status_counts(&conn)?;
    let total = match status_filter {
        None => counts.active + counts.missing + counts.disallowed,
        Some(DocumentStatus::Active) => counts.active,
        Some(DocumentStatus::Missing) => counts.missing,
        Some(DocumentStatus::Disallowed) => counts.disallowed,
    };

    match mode {
        OutputMode::Human => Ok(render_list_human(&docs, total, &counts)),
        OutputMode::Json => {
            let items = docs
                .into_iter()
                .map(|d| DocsListItemJson {
                    id: d.id,
                    title: d.title,
                    url: d.canonical_url,
                    status: d.status.as_str(),
                    status_reason: d.status_reason.map(|r| r.as_str()),
                    chunk_count: d.chunk_count,
                    last_fetched_at: d.last_fetched_at,
                })
                .collect();
            let payload = DocsListJson {
                documents: items,
                total,
                counts: DocsCountsJson {
                    active: counts.active,
                    missing: counts.missing,
                    disallowed: counts.disallowed,
                    active_chunks: counts.active_chunks,
                },
            };
            Ok(output::render_json(&payload)?)
        }
    }
}

/// Shows one stored document (`s247 docs show <id>`).
pub fn show(
    report: &ConfigReport,
    args: &DocsShowArgs,
    mode: OutputMode,
    verbose: u8,
) -> Result<String, AppError> {
    let Some(conn) = runtime::open_read(report)? else {
        if mode == OutputMode::Human {
            let _ = writeln!(std::io::stderr(), "{}", runtime::NO_DATABASE_HINT);
        }
        return Err(AppError::NotFound {
            what: "document",
            id: args.id,
        });
    };

    let Some(doc) = documents::get_document(&conn, args.id)? else {
        return Err(AppError::NotFound {
            what: "document",
            id: args.id,
        });
    };

    match mode {
        OutputMode::Human => Ok(render_show_human(&doc, verbose)),
        OutputMode::Json => {
            let payload = DocsShowJson {
                id: doc.summary.id,
                title: &doc.summary.title,
                canonical_url: &doc.summary.canonical_url,
                status: doc.summary.status.as_str(),
                status_reason: doc.summary.status_reason.map(|r| r.as_str()),
                chunk_count: doc.summary.chunk_count,
                last_fetched_at: &doc.summary.last_fetched_at,
                description: doc.description.as_deref(),
                breadcrumbs: doc.breadcrumbs.as_deref(),
                char_count: doc.char_count,
                clean_text: &doc.clean_text,
                http_status: doc.http_status,
                etag: doc.etag.as_deref(),
                last_modified: doc.last_modified.as_deref(),
                first_seen_at: &doc.first_seen_at,
                last_changed_at: &doc.last_changed_at,
                chunks: doc
                    .chunks
                    .iter()
                    .map(|c| DocsShowChunkJson {
                        index: c.index,
                        section_path: &c.section_path,
                        char_count: c.char_count,
                        stable_chunk_id: &c.stable_chunk_id,
                    })
                    .collect(),
            };
            Ok(output::render_json(&payload)?)
        }
    }
}

fn render_list_human(docs: &[DocumentSummary], total: u64, counts: &StatusCounts) -> String {
    if docs.is_empty() {
        return "No documents match.\n".to_string();
    }

    let id_width = docs
        .iter()
        .map(|d| d.id.to_string().len())
        .max()
        .unwrap_or(2)
        .max(2);

    let mut out = String::new();
    let _ = writeln!(
        out,
        "{:<id_width$}  {:<10}  {:>6}  TITLE",
        "ID", "STATUS", "CHUNKS"
    );
    for doc in docs {
        let title = truncate_chars(&doc.title, TITLE_TRUNCATE_CHARS);
        let _ = writeln!(
            out,
            "{:<id_width$}  {:<10}  {:>6}  {}",
            doc.id,
            doc.status.as_str(),
            doc.chunk_count,
            title
        );
        let _ = writeln!(out, "    {}", doc.canonical_url);
    }

    let _ = writeln!(
        out,
        "Showing {} of {} documents (ACTIVE {}, MISSING {}, DISALLOWED {}).",
        docs.len(),
        total,
        counts.active,
        counts.missing,
        counts.disallowed
    );
    out
}

fn render_show_human(doc: &DocumentDetail, verbose: u8) -> String {
    let mut out = String::new();
    let status_text = match doc.summary.status_reason {
        Some(reason) => format!("{} ({})", doc.summary.status.as_str(), reason.as_str()),
        None => doc.summary.status.as_str().to_string(),
    };

    let _ = writeln!(out, "ID:           {}", doc.summary.id);
    let _ = writeln!(out, "Title:        {}", doc.summary.title);
    let _ = writeln!(out, "URL:          {}", doc.summary.canonical_url);
    let _ = writeln!(out, "Status:       {status_text}");
    let _ = writeln!(
        out,
        "Breadcrumbs:  {}",
        doc.breadcrumbs.as_deref().unwrap_or("(none)")
    );
    let _ = writeln!(
        out,
        "Description:  {}",
        doc.description.as_deref().unwrap_or("(none)")
    );
    let _ = writeln!(out, "HTTP status:  {}", doc.http_status);
    let _ = writeln!(out, "First seen:   {}", doc.first_seen_at);
    let _ = writeln!(out, "Last changed: {}", doc.last_changed_at);
    let _ = writeln!(out, "Last fetched: {}", doc.summary.last_fetched_at);
    let _ = writeln!(out, "Chunks:       {}", doc.summary.chunk_count);

    let _ = writeln!(out, "\nChunks:");
    if doc.chunks.is_empty() {
        let _ = writeln!(out, "  (none)");
    } else {
        for chunk in &doc.chunks {
            let _ = writeln!(
                out,
                "  [{}] {} ({} chars)",
                chunk.index, chunk.section_path, chunk.char_count
            );
        }
    }

    let _ = writeln!(out, "\nContent:");
    let total_chars = doc.clean_text.chars().count();
    if verbose > 0 || total_chars <= CONTENT_PREVIEW_CHARS {
        let _ = writeln!(out, "{}", doc.clean_text);
    } else {
        let byte_end = doc
            .clean_text
            .char_indices()
            .nth(CONTENT_PREVIEW_CHARS)
            .map_or(doc.clean_text.len(), |(idx, _)| idx);
        let preview = &doc.clean_text[..byte_end];
        let remaining = total_chars - CONTENT_PREVIEW_CHARS;
        let _ = writeln!(out, "{preview}");
        let _ = writeln!(out, "… ({remaining} more chars; use -v to show all)");
    }

    out
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let end = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(idx, _)| idx);
    format!("{}…", &text[..end])
}
