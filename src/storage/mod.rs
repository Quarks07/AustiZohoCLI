//! SQLite connection setup, migrations, and repository APIs.

pub mod documents;
pub mod embeddings;
pub mod migrations;
pub mod runs;

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

/// Errors returned by storage setup, migration verification, and repository calls.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migration {version} failed: {reason}")]
    Migration { version: i64, reason: String },
    #[error("invalid status: {reason}")]
    InvalidStatus { reason: String },
    #[error("{what} {id} not found")]
    NotFound { what: &'static str, id: i64 },
    #[error("duplicate stable_chunk_id in batch: {stable_chunk_id}")]
    DuplicateChunkId { stable_chunk_id: String },
}

/// Applies required SQLite pragmas on `conn`.
pub fn apply_pragmas(conn: &Connection) -> Result<(), StorageError> {
    conn.busy_timeout(Duration::from_millis(5000))?;
    let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA synchronous = NORMAL;",
    )?;
    Ok(())
}

/// Opens a file-backed SQLite database, applies pragmas, and runs pending migrations.
pub fn open(path: impl AsRef<Path>) -> Result<Connection, StorageError> {
    let conn = Connection::open(path)?;
    apply_pragmas(&conn)?;
    migrations::run_migrations(&conn)?;
    Ok(conn)
}

/// Opens an in-memory SQLite database, applies pragmas, and runs pending migrations.
pub fn open_in_memory() -> Result<Connection, StorageError> {
    let conn = Connection::open_in_memory()?;
    apply_pragmas(&conn)?;
    migrations::run_migrations(&conn)?;
    Ok(conn)
}

/// Runs `f` inside a transaction when `conn` is in autocommit mode, or a savepoint otherwise.
pub(crate) fn with_tx<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, StorageError>,
) -> Result<T, StorageError> {
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let result = f(&tx)?;
        tx.commit()?;
        Ok(result)
    } else {
        conn.execute_batch("SAVEPOINT s247_tx;")?;
        match f(conn) {
            Ok(result) => {
                conn.execute_batch("RELEASE SAVEPOINT s247_tx;")?;
                Ok(result)
            }
            Err(err) => {
                let _ =
                    conn.execute_batch("ROLLBACK TO SAVEPOINT s247_tx; RELEASE SAVEPOINT s247_tx;");
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_pragmas(conn: &Connection, expected_journal: &str) {
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .expect("foreign_keys");
        assert_eq!(fk, 1);

        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .expect("journal_mode");
        assert_eq!(journal.to_lowercase(), expected_journal);

        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .expect("synchronous");
        assert_eq!(sync, 1);

        let busy: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .expect("busy_timeout");
        assert_eq!(busy, 5000);
    }

    #[test]
    fn open_sets_required_pragmas_and_runs_migrations() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("s247.db");
        let conn = open(&db_path).expect("open file db");
        assert_pragmas(&conn, "wal");

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .expect("count migrations");
        assert_eq!(
            count,
            i64::try_from(migrations::MIGRATIONS.len()).expect("len")
        );
    }

    #[test]
    fn open_in_memory_sets_required_pragmas_and_runs_migrations() {
        let conn = open_in_memory().expect("open memory db");
        assert_pragmas(&conn, "memory");

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .expect("count migrations");
        assert_eq!(
            count,
            i64::try_from(migrations::MIGRATIONS.len()).expect("len")
        );
    }
}
