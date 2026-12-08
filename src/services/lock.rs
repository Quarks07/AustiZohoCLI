use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// File name of the advisory lock taken by `update` and `index` inside the data dir.
pub const LOCK_FILENAME: &str = "s247.lock";

/// Errors from taking the run lock.
#[derive(Debug, Error)]
pub enum LockError {
    #[error(
        "another s247 `update` or `index` is already running (lock held on {path}); wait for it to finish"
    )]
    Busy { path: PathBuf },

    #[error("failed to open lock file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// An exclusive OS-level advisory lock on `<data_dir>/s247.lock` (SPEC 9.11).
///
/// The OS releases the lock when the file is closed or the process dies, so a crash or
/// SIGKILL never leaves a stale lock behind. Dropping the guard releases it.
#[derive(Debug)]
pub struct RunLock {
    _file: File,
    path: PathBuf,
}

impl RunLock {
    /// Takes the lock without waiting. Returns `LockError::Busy` if another process holds it.
    pub fn try_acquire(data_dir: &Path) -> Result<Self, LockError> {
        let path = data_dir.join(LOCK_FILENAME);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
            .map_err(|source| LockError::Io {
                path: path.clone(),
                source,
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file, path }),
            Err(TryLockError::WouldBlock) => Err(LockError::Busy { path }),
            Err(TryLockError::Error(source)) => Err(LockError::Io { path, source }),
        }
    }

    /// Path of the lock file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::{LockError, RunLock};

    #[test]
    fn second_lock_is_busy_until_first_is_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = RunLock::try_acquire(dir.path()).expect("first lock");
        match RunLock::try_acquire(dir.path()) {
            Err(LockError::Busy { path }) => assert_eq!(path, first.path()),
            other => panic!("expected Busy, got {other:?}"),
        }
        drop(first);
        RunLock::try_acquire(dir.path()).expect("lock after release");
    }
}
