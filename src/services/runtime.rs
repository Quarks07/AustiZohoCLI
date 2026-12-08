//! Shared helpers for commands that use the database or Ollama.

use std::fs;
use std::time::Duration;

use rusqlite::Connection;

use crate::config::ConfigReport;
use crate::error::AppError;
use crate::ollama::{OllamaClient, Timeouts};
use crate::services::lock::RunLock;
use crate::storage;

/// Opens the existing database for reading. Returns `Ok(None)` when it has not been created
/// yet (no `s247 update` so far). Never creates the data dir or the database file.
pub fn open_read(report: &ConfigReport) -> Result<Option<Connection>, AppError> {
    let db_path = &report.paths.db_path;
    if !db_path.is_file() {
        return Ok(None);
    }
    Ok(Some(storage::open(db_path)?))
}

/// Creates the data dir if needed, takes the run lock, opens the database (running
/// migrations), and marks runs left `RUNNING` by a dead process as `ABORTED`.
///
/// Used by `update` and `index`. Keep the returned lock alive for the whole command.
pub fn open_write(report: &ConfigReport) -> Result<(RunLock, Connection), AppError> {
    let data_dir = &report.paths.data_dir;
    fs::create_dir_all(data_dir)?;
    let lock = RunLock::try_acquire(data_dir)?;
    let conn = storage::open(&report.paths.db_path)?;
    let aborted = storage::runs::abort_stale_runs(&conn)?;
    if aborted > 0 {
        tracing::warn!(
            aborted,
            "marked crawl runs left RUNNING by an ended process as ABORTED"
        );
    }
    Ok((lock, conn))
}

/// Builds the loopback-only Ollama client from the loaded config.
pub fn ollama_client(report: &ConfigReport) -> Result<OllamaClient, AppError> {
    let timeouts = Timeouts {
        probe: Duration::from_secs(report.config.ollama.probe_timeout_secs),
        request: Duration::from_secs(report.config.ollama.request_timeout_secs),
    };
    Ok(OllamaClient::new(&report.endpoint, timeouts)?)
}

/// The human-mode hint printed when a read command finds no database yet.
pub const NO_DATABASE_HINT: &str =
    "No documentation stored yet. Run `s247 update` to download the Site24x7 help docs.";
