use std::fmt::Write as _;

use serde::Serialize;

use crate::cli::IndexArgs;
use crate::config::ConfigReport;
use crate::error::AppError;
use crate::ollama::OllamaError;
use crate::output::{self, OutputMode};
use crate::retrieval::embedder::{self, OllamaEmbedder};
use crate::retrieval::indexer::{self, IndexOptions, IndexReport};
use crate::services::runtime;
use crate::storage;

#[derive(Serialize)]
struct IndexCoverageJson {
    current: u64,
    total: u64,
    percent: f64,
}

#[derive(Serialize)]
struct IndexReportJson<'a> {
    model: &'a str,
    model_digest: Option<&'a str>,
    dry_run: bool,
    active_chunks: u64,
    pending: u64,
    embedded: u64,
    skipped: u64,
    failed: u64,
    coverage: IndexCoverageJson,
    dimensions: &'a [u32],
    elapsed_ms: u128,
}

/// Embeds stored chunks with the local embedding model (`s247 index`).
pub fn run(report: &ConfigReport, args: &IndexArgs, mode: OutputMode) -> Result<String, AppError> {
    let (_lock, conn) = runtime::open_write(report)?;
    let counts = storage::documents::status_counts(&conn)?;
    if counts.active_chunks == 0 {
        return Err(AppError::NotReady {
            message: "No documentation stored yet. Run `s247 update` first.".to_owned(),
        });
    }

    let client = runtime::ollama_client(report)?;
    let model = &report.config.ollama.embedding_model;
    let digest = match embedder::model_digest(&client, model) {
        Ok(Some(digest)) => Some(digest),
        Ok(None) => {
            return Err(AppError::NotReady {
                message: format!(
                    "Embedding model `{model}` is not installed in Ollama. Fix: ollama pull {model}"
                ),
            });
        }
        Err(OllamaError::Unreachable(_)) if args.dry_run => None,
        Err(err) => return Err(err.into()),
    };

    let provider = OllamaEmbedder::new(client, model.as_str());
    let opts = IndexOptions {
        batch_size: args.batch_size as usize,
        force: args.force,
        dry_run: args.dry_run,
    };
    let mut progress = |done: u64, total: u64| {
        tracing::info!(done, total, model = %model, "embedding progress");
    };
    let idx_report =
        indexer::index_chunks(&conn, &provider, digest.as_deref(), &opts, &mut progress)?;

    match mode {
        OutputMode::Human => Ok(render_human(&idx_report)),
        OutputMode::Json => Ok(output::render_json(&to_json(&idx_report))?),
    }
}

fn coverage_percent(current: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        (current as f64 / total as f64) * 100.0
    }
}

fn short_digest(digest: &str) -> String {
    let hex = digest.strip_prefix("sha256:").unwrap_or(digest);
    hex.chars().take(12).collect()
}

fn render_human(report: &IndexReport) -> String {
    let mut out = String::new();
    let heading = if report.dry_run {
        "Dry run: nothing was embedded"
    } else {
        "Index complete"
    };
    let _ = writeln!(out, "{heading}");

    let model_value = match report.model_digest.as_deref() {
        Some(digest) => format!("{} (digest {})", report.model, short_digest(digest)),
        None => report.model.clone(),
    };
    let (work_label, work_count) = if report.dry_run {
        ("Pending:", report.pending)
    } else {
        ("Embedded:", report.embedded)
    };
    let pct = coverage_percent(report.coverage_current, report.active_chunks);
    let coverage_value = format!(
        "{} / {} ({pct:.1}%)",
        report.coverage_current, report.active_chunks
    );
    let dims_value = if report.dimensions.is_empty() {
        "none".to_owned()
    } else {
        report
            .dimensions
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let elapsed_value = format!("{:.1}s", report.elapsed_ms as f64 / 1000.0);

    let _ = writeln!(out, "  {:<17}{model_value}", "Model:");
    let _ = writeln!(out, "  {:<17}{}", "Active chunks:", report.active_chunks);
    let _ = writeln!(out, "  {:<17}{work_count}", work_label);
    let _ = writeln!(out, "  {:<17}{}", "Already current:", report.skipped);
    let _ = writeln!(out, "  {:<17}{}", "Failed:", report.failed);
    let _ = writeln!(out, "  {:<17}{coverage_value}", "Coverage:");
    let _ = writeln!(out, "  {:<17}{dims_value}", "Dimensions:");
    let _ = writeln!(out, "  {:<17}{elapsed_value}", "Elapsed:");

    if report.failed > 0 {
        let _ = writeln!(
            out,
            "Some chunks failed; run `s247 index` again to retry them."
        );
    }

    out
}

fn to_json(report: &IndexReport) -> IndexReportJson<'_> {
    IndexReportJson {
        model: &report.model,
        model_digest: report.model_digest.as_deref(),
        dry_run: report.dry_run,
        active_chunks: report.active_chunks,
        pending: report.pending,
        embedded: report.embedded,
        skipped: report.skipped,
        failed: report.failed,
        coverage: IndexCoverageJson {
            current: report.coverage_current,
            total: report.active_chunks,
            percent: coverage_percent(report.coverage_current, report.active_chunks),
        },
        dimensions: &report.dimensions,
        elapsed_ms: report.elapsed_ms,
    }
}
