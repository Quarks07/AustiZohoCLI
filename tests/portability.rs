//! Guards for the Linux -> Apple Silicon macOS portability rules.
//! Every test here is offline and deterministic.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn bundled_sqlite_opens_a_wal_database_with_foreign_keys() {
    let dir = tempfile::tempdir().expect("temp dir");
    let conn = rusqlite::Connection::open(dir.path().join("probe.db")).expect("open db");

    let mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("set WAL");
    assert_eq!(mode.to_lowercase(), "wal");

    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .expect("enable foreign keys");
    let fk: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
        .expect("read foreign_keys");
    assert_eq!(fk, 1);

    // The bundled build must be a modern SQLite 3 regardless of the host's system library.
    assert!(
        rusqlite::version_number() >= 3_045_000,
        "{}",
        rusqlite::version()
    );
}

#[test]
fn rustls_blocking_client_builds_without_proxies() {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build();
    assert!(client.is_ok(), "{:?}", client.err());
}

#[test]
fn project_dirs_resolve_on_this_platform() {
    let dirs = directories::ProjectDirs::from("", "", "s247").expect("home directory is known");
    assert!(dirs.data_dir().is_absolute());
    assert!(dirs.config_dir().is_absolute());
}

#[test]
fn lockfile_has_no_openssl_or_native_tls() {
    let lock = std::fs::read_to_string(repo_root().join("Cargo.lock")).expect("read Cargo.lock");
    for banned in ["openssl-sys", "native-tls", "openssl"] {
        let needle = format!("name = \"{banned}\"");
        assert!(!lock.contains(&needle), "Cargo.lock contains {banned}");
    }
}

fn collect_paths(dir: &Path, root: &Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let name = entry.file_name();
        if matches!(name.to_str(), Some(".git" | "target" | ".hymenter")) {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .expect("path under repo root")
            .to_string_lossy()
            .into_owned();
        out.push(rel);
        if entry.file_type().expect("file type").is_dir() {
            collect_paths(&path, root, out);
        }
    }
}

#[test]
fn no_two_paths_differ_only_by_case() {
    let root = repo_root();
    let mut paths = Vec::new();
    collect_paths(&root, &root, &mut paths);

    let mut seen: HashMap<String, String> = HashMap::new();
    for path in paths {
        if let Some(previous) = seen.insert(path.to_lowercase(), path.clone()) {
            panic!("paths collide on case-insensitive filesystems: {previous} and {path}");
        }
    }
}
