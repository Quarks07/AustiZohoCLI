//! Checksummed, transactional SQLite schema migrations.

use std::collections::HashMap;

use rusqlite::{Connection, params};

use crate::hashing::sha256_hex;
use crate::storage::{StorageError, with_tx};

/// A single SQL schema migration embedded in the binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Embedded schema migrations applied by [`run_migrations`].
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "initial",
        sql: include_str!("../../migrations/0001_initial.sql"),
    },
    Migration {
        version: 2,
        name: "fts5",
        sql: include_str!("../../migrations/0002_fts5.sql"),
    },
];

/// Applies all embedded [`MIGRATIONS`] to `conn`.
pub fn run_migrations(conn: &Connection) -> Result<(), StorageError> {
    run_migrations_with(conn, MIGRATIONS)
}

/// Validates and applies `migrations` against `conn`, recording checksums in `schema_migrations`.
pub fn run_migrations_with(
    conn: &Connection,
    migrations: &[Migration],
) -> Result<(), StorageError> {
    validate_migration_list(migrations)?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
           version INTEGER PRIMARY KEY,
           name TEXT NOT NULL,
           checksum TEXT NOT NULL,
           applied_at TEXT NOT NULL
         );",
    )?;

    let mut stmt =
        conn.prepare("SELECT version, name, checksum FROM schema_migrations ORDER BY version ASC")?;
    let applied_rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;

    let mut applied = HashMap::new();
    for row in applied_rows {
        let (version, name, checksum) = row?;
        applied.insert(version, (name, checksum));
    }
    drop(stmt);

    let by_version: HashMap<i64, &Migration> = migrations
        .iter()
        .map(|m| (i64::from(m.version), m))
        .collect();

    for (version, (applied_name, applied_checksum)) in &applied {
        let Some(migration) = by_version.get(version) else {
            return Err(StorageError::Migration {
                version: *version,
                reason: format!("applied migration version {version} is unknown to this binary"),
            });
        };
        if applied_name != migration.name {
            return Err(StorageError::Migration {
                version: *version,
                reason: format!(
                    "migration name mismatch: database has `{applied_name}`, binary has `{}`",
                    migration.name
                ),
            });
        }
        let expected_checksum = sha256_hex(migration.sql.as_bytes());
        if *applied_checksum != expected_checksum {
            return Err(StorageError::Migration {
                version: *version,
                reason: format!(
                    "migration checksum mismatch: database has `{applied_checksum}`, binary has `{expected_checksum}`"
                ),
            });
        }
    }

    for migration in migrations {
        let version_i64 = i64::from(migration.version);
        if applied.contains_key(&version_i64) {
            continue;
        }
        let checksum = sha256_hex(migration.sql.as_bytes());
        with_tx(conn, |tx| {
            tx.execute_batch(migration.sql)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name, checksum, applied_at)
                 VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%SZ','now'))",
                params![version_i64, migration.name, checksum],
            )?;
            Ok(())
        })?;
    }

    Ok(())
}

fn validate_migration_list(migrations: &[Migration]) -> Result<(), StorageError> {
    for (idx, migration) in migrations.iter().enumerate() {
        let expected = u32::try_from(idx + 1).map_err(|_| StorageError::Migration {
            version: i64::from(migration.version),
            reason: "migration index overflow".to_string(),
        })?;
        if migration.version != expected {
            return Err(StorageError::Migration {
                version: i64::from(migration.version),
                reason: format!(
                    "migration versions must be strictly increasing from 1 with no gaps or duplicates (expected {expected}, got {})",
                    migration.version
                ),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::apply_pragmas;

    fn fresh_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory");
        apply_pragmas(&conn).expect("pragmas");
        conn
    }

    #[test]
    fn running_migrations_twice_is_noop() {
        let conn = fresh_conn();
        run_migrations_with(&conn, MIGRATIONS).expect("first run");
        run_migrations_with(&conn, MIGRATIONS).expect("second run");

        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))
            .expect("count");
        assert_eq!(count, i64::try_from(MIGRATIONS.len()).expect("len"));

        let (ver, name, checksum): (i64, String, String) = conn
            .query_row(
                "SELECT version, name, checksum FROM schema_migrations WHERE version = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("row");
        assert_eq!(ver, 1);
        assert_eq!(name, "initial");
        assert_eq!(checksum, sha256_hex(MIGRATIONS[0].sql.as_bytes()));
    }

    #[test]
    fn rejects_changed_checksum_for_applied_version() {
        let conn = fresh_conn();
        let v1 = [Migration {
            version: 1,
            name: "create_t",
            sql: "CREATE TABLE t (id INTEGER PRIMARY KEY);",
        }];
        run_migrations_with(&conn, &v1).expect("v1");

        let modified = [Migration {
            version: 1,
            name: "create_t",
            sql: "CREATE TABLE t (id INTEGER PRIMARY KEY, x TEXT);",
        }];
        let err = run_migrations_with(&conn, &modified).expect_err("must reject changed checksum");
        assert!(matches!(err, StorageError::Migration { version: 1, .. }));
    }

    #[test]
    fn rejects_changed_name_for_applied_version() {
        let conn = fresh_conn();
        let v1 = [Migration {
            version: 1,
            name: "first",
            sql: "CREATE TABLE t (id INTEGER PRIMARY KEY);",
        }];
        run_migrations_with(&conn, &v1).expect("v1");

        let renamed = [Migration {
            version: 1,
            name: "renamed",
            sql: "CREATE TABLE t (id INTEGER PRIMARY KEY);",
        }];
        let err = run_migrations_with(&conn, &renamed).expect_err("must reject changed name");
        assert!(matches!(err, StorageError::Migration { version: 1, .. }));
    }

    #[test]
    fn rejects_unknown_applied_version() {
        let conn = fresh_conn();
        let v1_v2 = [
            Migration {
                version: 1,
                name: "one",
                sql: "CREATE TABLE t1 (id INTEGER PRIMARY KEY);",
            },
            Migration {
                version: 2,
                name: "two",
                sql: "CREATE TABLE t2 (id INTEGER PRIMARY KEY);",
            },
        ];
        run_migrations_with(&conn, &v1_v2).expect("apply two");

        let err = run_migrations_with(&conn, &v1_v2[..1]).expect_err("must reject unknown v2");
        assert!(matches!(err, StorageError::Migration { version: 2, .. }));
    }

    #[test]
    fn rejects_non_monotonic_gap_or_duplicate_versions() {
        let conn = fresh_conn();

        let start_zero = [Migration {
            version: 0,
            name: "zero",
            sql: "SELECT 1;",
        }];
        assert!(matches!(
            run_migrations_with(&conn, &start_zero),
            Err(StorageError::Migration { version: 0, .. })
        ));

        let start_two = [Migration {
            version: 2,
            name: "two",
            sql: "SELECT 1;",
        }];
        assert!(matches!(
            run_migrations_with(&conn, &start_two),
            Err(StorageError::Migration { version: 2, .. })
        ));

        let gap = [
            Migration {
                version: 1,
                name: "one",
                sql: "SELECT 1;",
            },
            Migration {
                version: 3,
                name: "three",
                sql: "SELECT 1;",
            },
        ];
        assert!(matches!(
            run_migrations_with(&conn, &gap),
            Err(StorageError::Migration { version: 3, .. })
        ));

        let dup = [
            Migration {
                version: 1,
                name: "one",
                sql: "SELECT 1;",
            },
            Migration {
                version: 1,
                name: "one_dup",
                sql: "SELECT 1;",
            },
        ];
        assert!(matches!(
            run_migrations_with(&conn, &dup),
            Err(StorageError::Migration { version: 1, .. })
        ));
    }

    #[test]
    fn failed_migration_rolls_back_its_sql_changes() {
        let conn = fresh_conn();
        let bad = [Migration {
            version: 1,
            name: "bad",
            sql: "CREATE TABLE temp_ok (id INTEGER PRIMARY KEY); INVALID SQL STATEMENT;",
        }];
        assert!(run_migrations_with(&conn, &bad).is_err());

        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'temp_ok'",
                [],
                |r| r.get(0),
            )
            .expect("query sqlite_master");
        assert_eq!(exists, 0);
    }
}
