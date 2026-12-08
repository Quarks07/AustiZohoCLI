use std::fmt::Write as _;
use std::fs;
use std::time::Duration;

use serde::Serialize;

use crate::cli::UpdateArgs;
use crate::config::ConfigReport;
use crate::crawler::chunk::ChunkingConfig;
use crate::crawler::engine::{
    CrawlCounters, CrawlEvent, CrawlOptions, CrawlReport, EngineError, crawl,
};
use crate::crawler::error::CrawlError;
use crate::crawler::extract::ExtractConfig;
use crate::crawler::fetch::{DEFAULT_MAX_BODY_BYTES, FetchOptions, HttpTransport};
use crate::crawler::url::ScopePolicy;
use crate::error::AppError;
use crate::output::{self, OutputMode};
use crate::services::runtime;
use crate::storage::runs::RunStatus;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize)]
struct UpdateCountersJson {
    visited: u64,
    new: u64,
    updated: u64,
    unchanged: u64,
    not_modified: u64,
    missing: u64,
    disallowed: u64,
    failed: u64,
    skipped: u64,
}

impl From<CrawlCounters> for UpdateCountersJson {
    fn from(c: CrawlCounters) -> Self {
        Self {
            visited: c.visited,
            new: c.new,
            updated: c.updated,
            unchanged: c.unchanged,
            not_modified: c.not_modified,
            missing: c.missing,
            disallowed: c.disallowed,
            failed: c.failed,
            skipped: c.skipped,
        }
    }
}

#[derive(Serialize)]
struct UpdateJson<'a> {
    run_id: i64,
    dry_run: bool,
    seeds: &'a [String],
    counters: UpdateCountersJson,
    pages_limit_reached: bool,
    elapsed_ms: u64,
    status: &'static str,
}

/// Runs a crawl of the Site24x7 help docs (`s247 update`).
pub fn run(report: &ConfigReport, args: &UpdateArgs, mode: OutputMode) -> Result<String, AppError> {
    let raw_seeds = collect_raw_seeds(report, args)?;
    validate_seeds_before_lock(report, &raw_seeds)?;

    let (_lock, conn) = runtime::open_write(report)?;
    let transport = HttpTransport::new(
        &report.config.crawl.user_agent,
        CONNECT_TIMEOUT,
        TOTAL_TIMEOUT,
        DEFAULT_MAX_BODY_BYTES,
    )?;

    let max_pages = args.max_pages.unwrap_or(report.config.crawl.max_pages);
    let max_depth = args.max_depth.unwrap_or(report.config.crawl.max_depth);

    let opts = CrawlOptions {
        seeds: raw_seeds,
        allowed_host: report.config.crawl.allowed_host.clone(),
        allowed_path_prefix: report.config.crawl.allowed_path_prefix.clone(),
        max_pages,
        max_depth,
        request_delay_ms: report.config.crawl.request_delay_ms,
        dry_run: args.dry_run,
        force: args.force,
        fetch: FetchOptions::default(),
        extract: ExtractConfig::default(),
        chunking: ChunkingConfig {
            target_chars: report.config.chunking.target_chars,
            max_chars: report.config.chunking.max_chars,
            min_chars: report.config.chunking.min_chars,
            overlap_chars: report.config.chunking.overlap_chars,
            respect_headings: report.config.chunking.respect_headings,
        },
    };

    let mut on_event = |event: &CrawlEvent| {
        tracing::info!(
            url = %event.url,
            outcome = event.outcome.as_str(),
            depth = event.depth,
            detail = event.detail.as_deref().unwrap_or(""),
            "crawl page"
        );
    };

    let crawl_report = crawl(&conn, &transport, &opts, &mut on_event).map_err(|err| match err {
        EngineError::Crawl(e) => AppError::Crawl(e),
        EngineError::Storage(e) => AppError::Storage(e),
    })?;

    match mode {
        OutputMode::Human => Ok(render_human(&crawl_report, args.dry_run, max_pages)),
        OutputMode::Json => {
            let payload = UpdateJson {
                run_id: crawl_report.run_id,
                dry_run: args.dry_run,
                seeds: &crawl_report.seeds,
                counters: crawl_report.counters.into(),
                pages_limit_reached: crawl_report.pages_limit_reached,
                elapsed_ms: crawl_report.elapsed_ms,
                status: RunStatus::Completed.as_str(),
            };
            Ok(output::render_json(&payload)?)
        }
    }
}

fn collect_raw_seeds(report: &ConfigReport, args: &UpdateArgs) -> Result<Vec<String>, AppError> {
    let mut seeds = args.seeds.clone();
    if let Some(path) = &args.seed_file {
        let contents = fs::read_to_string(path)?;
        for line in contents.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            seeds.push(trimmed.to_string());
        }
    }

    if args.seeds.is_empty() && args.seed_file.is_none() {
        seeds.extend(report.config.crawl.seed_urls.iter().cloned());
    }

    Ok(seeds)
}

fn validate_seeds_before_lock(
    report: &ConfigReport,
    raw_seeds: &[String],
) -> Result<(), CrawlError> {
    let scope = ScopePolicy::new(
        &report.config.crawl.allowed_host,
        &report.config.crawl.allowed_path_prefix,
    )
    .map_err(|err| CrawlError::Scope(err.to_string()))?;

    if raw_seeds.is_empty() {
        return Err(CrawlError::Seed {
            url: String::new(),
            reason: "no seed URLs provided".to_string(),
        });
    }

    for raw in raw_seeds {
        scope.normalize(None, raw).map_err(|err| CrawlError::Seed {
            url: raw.clone(),
            reason: err.to_string(),
        })?;
    }

    Ok(())
}

fn render_human(report: &CrawlReport, dry_run: bool, max_pages: u32) -> String {
    let mut out = String::new();
    if dry_run {
        let _ = writeln!(
            out,
            "Dry run complete (run {}): no changes were saved",
            report.run_id
        );
    } else {
        let _ = writeln!(out, "Update complete (run {})", report.run_id);
    }

    let c = report.counters;
    let rows = [
        ("Pages visited:", c.visited),
        ("New:", c.new),
        ("Updated:", c.updated),
        ("Unchanged:", c.unchanged),
        ("Not modified:", c.not_modified),
        ("Missing:", c.missing),
        ("Disallowed:", c.disallowed),
        ("Failed:", c.failed),
        ("Skipped:", c.skipped),
    ];
    for (label, value) in rows {
        let _ = writeln!(out, "  {label:<16}{value:>3}");
    }

    let elapsed_secs = report.elapsed_ms as f64 / 1000.0;
    let _ = writeln!(
        out,
        "  {:<16}{:>5}",
        "Elapsed:",
        format!("{elapsed_secs:.1}s")
    );

    if report.pages_limit_reached {
        let _ = writeln!(
            out,
            "\nStopped at the page limit ({max_pages}). Raise it with --max-pages."
        );
    }

    if !dry_run && (c.new + c.updated) > 0 {
        let _ = writeln!(
            out,
            "\nNext: run `s247 index` to embed new and changed chunks."
        );
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CliConfigOverrides, load_with};
    use crate::env::EnvSnapshot;
    use std::path::Path;
    use tempfile::tempdir;

    #[test]
    fn render_human_matches_layout_and_hint_rules() {
        let report = CrawlReport {
            run_id: 3,
            counters: CrawlCounters {
                visited: 42,
                new: 10,
                updated: 2,
                unchanged: 25,
                not_modified: 3,
                missing: 1,
                disallowed: 1,
                failed: 0,
                skipped: 0,
            },
            pages_limit_reached: false,
            elapsed_ms: 48_200,
            seeds: vec!["https://www.site24x7.com/help/".to_string()],
        };

        let normal = render_human(&report, false, 500);
        assert_eq!(
            normal,
            "\
Update complete (run 3)
  Pages visited:   42
  New:             10
  Updated:          2
  Unchanged:       25
  Not modified:     3
  Missing:          1
  Disallowed:       1
  Failed:           0
  Skipped:          0
  Elapsed:        48.2s

Next: run `s247 index` to embed new and changed chunks.
"
        );

        let dry = render_human(&report, true, 500);
        assert!(dry.starts_with("Dry run complete (run 3): no changes were saved\n"));
        assert!(!dry.contains("Next: run `s247 index`"));

        let mut no_changes = report.clone();
        no_changes.counters.new = 0;
        no_changes.counters.updated = 0;
        no_changes.pages_limit_reached = true;
        let limited = render_human(&no_changes, false, 500);
        assert!(limited.contains("Stopped at the page limit (500). Raise it with --max-pages."));
        assert!(!limited.contains("Next: run `s247 index`"));
    }

    #[test]
    fn collect_raw_seeds_orders_cli_before_seed_file_and_skips_comments() {
        let tmp = tempdir().expect("tempdir");
        let seed_file = tmp.path().join("seeds.txt");
        fs::write(
            &seed_file,
            "# comment\n\n  https://www.site24x7.com/help/b.html  \n",
        )
        .expect("write");

        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", tmp.path().to_str().expect("utf8")),
            ("S247_DATA_DIR", tmp.path().to_str().expect("utf8")),
        ]);
        let cfg = load_with(
            &CliConfigOverrides::default(),
            &env,
            None,
            Path::new(tmp.path()),
        )
        .expect("cfg");

        let args = UpdateArgs {
            seeds: vec!["https://www.site24x7.com/help/a.html".to_string()],
            seed_file: Some(seed_file),
            dry_run: false,
            max_pages: None,
            max_depth: None,
            force: false,
        };
        let collected = collect_raw_seeds(&cfg, &args).expect("collect");
        assert_eq!(
            collected,
            vec![
                "https://www.site24x7.com/help/a.html",
                "https://www.site24x7.com/help/b.html",
            ]
        );
    }

    #[test]
    fn update_json_serializes_expected_fields() {
        let payload = UpdateJson {
            run_id: 7,
            dry_run: false,
            seeds: &["https://www.site24x7.com/help/".to_string()],
            counters: CrawlCounters {
                visited: 1,
                new: 1,
                ..CrawlCounters::default()
            }
            .into(),
            pages_limit_reached: false,
            elapsed_ms: 123,
            status: RunStatus::Completed.as_str(),
        };
        let json_str = output::render_json(&payload).expect("json");
        let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("parse");
        assert_eq!(parsed["run_id"], 7);
        assert_eq!(parsed["dry_run"], false);
        assert_eq!(parsed["status"], "COMPLETED");
        assert_eq!(parsed["counters"]["skipped"], 0);
        assert_eq!(parsed["pages_limit_reached"], false);
        assert_eq!(parsed["elapsed_ms"], 123);
    }
}
