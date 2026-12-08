//! Crawl run lifecycle repository operations.

use std::fmt;
use std::str::FromStr;

use rusqlite::{Connection, params};

use crate::storage::{StorageError, with_tx};

/// Execution status of a crawl run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Running,
    Completed,
    Failed,
    Aborted,
}

impl RunStatus {
    /// Returns the SQL string representation for this run status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "RUNNING",
            Self::Completed => "COMPLETED",
            Self::Failed => "FAILED",
            Self::Aborted => "ABORTED",
        }
    }
}

impl fmt::Display for RunStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RunStatus {
    type Err = StorageError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "RUNNING" => Ok(Self::Running),
            "COMPLETED" => Ok(Self::Completed),
            "FAILED" => Ok(Self::Failed),
            "ABORTED" => Ok(Self::Aborted),
            other => Err(StorageError::InvalidStatus {
                reason: format!("unknown crawl run status `{other}`"),
            }),
        }
    }
}

/// Per-run page outcome counters persisted on completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RunCounters {
    pub visited: u64,
    pub new: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub not_modified: u64,
    pub missing: u64,
    pub disallowed: u64,
    pub failed: u64,
}

/// Summary of a stored crawl run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub id: i64,
    pub status: RunStatus,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub dry_run: bool,
    pub counters: RunCounters,
    pub error_summary: Option<String>,
}

fn u64_to_i64(val: u64, field: &str) -> Result<i64, StorageError> {
    i64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{field} value `{val}` overflows SQLite INTEGER"),
    })
}

fn i64_to_u64(val: i64, field: &str) -> Result<u64, StorageError> {
    u64::try_from(val).map_err(|_| StorageError::InvalidStatus {
        reason: format!("{field} value `{val}` cannot convert to u64"),
    })
}

/// Starts a new `RUNNING` crawl run with newline-joined `seeds` and returns its row ID.
pub fn start_run(conn: &Connection, seeds: &[String], dry_run: bool) -> Result<i64, StorageError> {
    let joined_seeds = seeds.join("\n");
    with_tx(conn, |tx| {
        tx.execute(
            "INSERT INTO crawl_runs (status, started_at, seeds, dry_run)
             VALUES ('RUNNING', strftime('%Y-%m-%dT%H:%M:%SZ','now'), ?1, ?2)",
            params![joined_seeds, i64::from(dry_run)],
        )?;
        Ok(tx.last_insert_rowid())
    })
}

/// Completes a crawl run with final status, counters, and optional error summary. Refuses `Running`.
pub fn finish_run(
    conn: &Connection,
    id: i64,
    status: RunStatus,
    counters: &RunCounters,
    error_summary: Option<&str>,
) -> Result<(), StorageError> {
    if status == RunStatus::Running {
        return Err(StorageError::InvalidStatus {
            reason: "finish_run cannot transition a run to RUNNING".to_string(),
        });
    }

    let visited = u64_to_i64(counters.visited, "visited")?;
    let new = u64_to_i64(counters.new, "new")?;
    let updated = u64_to_i64(counters.updated, "updated")?;
    let unchanged = u64_to_i64(counters.unchanged, "unchanged")?;
    let not_modified = u64_to_i64(counters.not_modified, "not_modified")?;
    let missing = u64_to_i64(counters.missing, "missing")?;
    let disallowed = u64_to_i64(counters.disallowed, "disallowed")?;
    let failed = u64_to_i64(counters.failed, "failed")?;

    with_tx(conn, |tx| {
        let changed = tx.execute(
            "UPDATE crawl_runs
             SET status = ?1,
                 finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                 pages_visited = ?2,
                 pages_new = ?3,
                 pages_updated = ?4,
                 pages_unchanged = ?5,
                 pages_not_modified = ?6,
                 pages_missing = ?7,
                 pages_disallowed = ?8,
                 pages_failed = ?9,
                 error_summary = ?10
             WHERE id = ?11",
            params![
                status.as_str(),
                visited,
                new,
                updated,
                unchanged,
                not_modified,
                missing,
                disallowed,
                failed,
                error_summary,
                id,
            ],
        )?;
        if changed == 0 {
            return Err(StorageError::NotFound {
                what: "crawl_run",
                id,
            });
        }
        Ok(())
    })
}

/// Marks any leftover `RUNNING` crawl runs as `ABORTED` and returns how many rows were updated.
pub fn abort_stale_runs(conn: &Connection) -> Result<usize, StorageError> {
    with_tx(conn, |tx| {
        let changed = tx.execute(
            "UPDATE crawl_runs
             SET status = 'ABORTED',
                 finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now'),
                 error_summary = 'aborted: process ended before the run finished'
             WHERE status = 'RUNNING'",
            [],
        )?;
        Ok(changed)
    })
}

/// Returns the most recently created crawl run, or `None` if no runs exist.
pub fn latest_run(conn: &Connection) -> Result<Option<RunSummary>, StorageError> {
    let mut stmt = conn.prepare(
        "SELECT id, status, started_at, finished_at, dry_run,
                pages_visited, pages_new, pages_updated, pages_unchanged,
                pages_not_modified, pages_missing, pages_disallowed, pages_failed,
                error_summary
         FROM crawl_runs
         ORDER BY id DESC
         LIMIT 1",
    )?;
    let mut rows = stmt.query([])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };

    let id: i64 = row.get(0)?;
    let status_raw: String = row.get(1)?;
    let started_at: String = row.get(2)?;
    let finished_at: Option<String> = row.get(3)?;
    let dry_run_raw: i64 = row.get(4)?;
    let visited: i64 = row.get(5)?;
    let new: i64 = row.get(6)?;
    let updated: i64 = row.get(7)?;
    let unchanged: i64 = row.get(8)?;
    let not_modified: i64 = row.get(9)?;
    let missing: i64 = row.get(10)?;
    let disallowed: i64 = row.get(11)?;
    let failed: i64 = row.get(12)?;
    let error_summary: Option<String> = row.get(13)?;

    Ok(Some(RunSummary {
        id,
        status: RunStatus::from_str(&status_raw)?,
        started_at,
        finished_at,
        dry_run: dry_run_raw != 0,
        counters: RunCounters {
            visited: i64_to_u64(visited, "pages_visited")?,
            new: i64_to_u64(new, "pages_new")?,
            updated: i64_to_u64(updated, "pages_updated")?,
            unchanged: i64_to_u64(unchanged, "pages_unchanged")?,
            not_modified: i64_to_u64(not_modified, "pages_not_modified")?,
            missing: i64_to_u64(missing, "pages_missing")?,
            disallowed: i64_to_u64(disallowed, "pages_disallowed")?,
            failed: i64_to_u64(failed, "pages_failed")?,
        },
        error_summary,
    }))
}
