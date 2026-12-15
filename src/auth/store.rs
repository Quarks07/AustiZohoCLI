use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::config::{AppConfig, DataCenter, write_secret_file};
use crate::error::AppError;

pub const KEYRING_SERVICE: &str = "s247-cli";
pub const KEYRING_ACCOUNT: &str = "zoho-oauth-tokens";
pub const TOKEN_EXPIRY_BUFFER_SECS: i64 = 60;

/// Persisted Zoho OAuth token set and associated metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenBundle {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub dc: DataCenter,
    pub scopes: Vec<String>,
}

impl TokenBundle {
    /// Returns `true` if the token is already expired or will expire within `buffer_secs`.
    pub fn is_expired_with_buffer(&self, buffer_secs: i64) -> bool {
        let now = Utc::now();
        let buffer = Duration::seconds(buffer_secs.max(0));
        now + buffer >= self.expires_at
    }

    /// Returns remaining seconds until `expires_at` (may be negative if already expired).
    pub fn remaining_ttl_secs(&self) -> i64 {
        (self.expires_at - Utc::now()).num_seconds()
    }
}

/// Storage abstraction for OAuth tokens.
pub trait TokenStore: Send + Sync {
    fn load(&self) -> Result<Option<TokenBundle>, AppError>;
    fn save(&self, bundle: &TokenBundle) -> Result<(), AppError>;
    fn delete(&self) -> Result<(), AppError>;
    fn backend_description(&self) -> String;
}

/// Primary token store backed by the OS credential manager (`keyring`).
#[derive(Debug, Clone)]
pub struct KeyringTokenStore {
    service: String,
    account: String,
}

impl Default for KeyringTokenStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
    }
}

impl KeyringTokenStore {
    pub fn new(service: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            service: service.into(),
            account: account.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, AppError> {
        keyring::Entry::new(&self.service, &self.account)
            .map_err(|e| AppError::TokenStore(format!("OS keyring entry init failed: {e}")))
    }
}

impl TokenStore for KeyringTokenStore {
    fn load(&self) -> Result<Option<TokenBundle>, AppError> {
        let entry = self.entry()?;
        match entry.get_password() {
            Ok(raw) => {
                let bundle: TokenBundle = serde_json::from_str(&raw).map_err(|e| {
                    AppError::TokenStore(format!("Corrupt token payload in OS keyring: {e}"))
                })?;
                Ok(Some(bundle))
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::TokenStore(format!("OS keyring read failed: {e}"))),
        }
    }

    fn save(&self, bundle: &TokenBundle) -> Result<(), AppError> {
        let entry = self.entry()?;
        let payload = serde_json::to_string(bundle)?;
        entry
            .set_password(&payload)
            .map_err(|e| AppError::TokenStore(format!("OS keyring write failed: {e}")))
    }

    fn delete(&self) -> Result<(), AppError> {
        let entry = self.entry()?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(AppError::TokenStore(format!(
                "OS keyring delete failed: {e}"
            ))),
        }
    }

    fn backend_description(&self) -> String {
        format!("os-keyring ({}/{})", self.service, self.account)
    }
}

/// Fallback file-based token store writing JSON to `<config_dir>/tokens.json` with `0600` permissions.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn default_location() -> Result<Self, AppError> {
        let path = AppConfig::config_dir()?.join("tokens.json");
        Ok(Self::new(path))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> Result<Option<TokenBundle>, AppError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = fs::read_to_string(&self.path)?;
        if raw.trim().is_empty() {
            return Ok(None);
        }
        let bundle: TokenBundle = serde_json::from_str(&raw).map_err(|e| {
            AppError::TokenStore(format!(
                "Failed to parse token file {}: {e}",
                self.path.display()
            ))
        })?;
        Ok(Some(bundle))
    }

    fn save(&self, bundle: &TokenBundle) -> Result<(), AppError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_string_pretty(bundle)?;
        write_secret_file(&self.path, payload.as_bytes())
    }

    fn delete(&self) -> Result<(), AppError> {
        if self.path.exists() {
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }

    fn backend_description(&self) -> String {
        format!("file ({})", self.path.display())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveBackend {
    Keyring,
    FileFallback,
}

/// Automatic wrapper that prefers `KeyringTokenStore` and falls back to `FileTokenStore`
/// if the OS keyring fails at runtime (e.g. headless Linux, WSL, CI).
pub struct HybridTokenStore {
    keyring: KeyringTokenStore,
    file: FileTokenStore,
    active: RwLock<ActiveBackend>,
}

impl HybridTokenStore {
    pub fn default_store() -> Result<Self, AppError> {
        Ok(Self::new(
            KeyringTokenStore::default(),
            FileTokenStore::default_location()?,
        ))
    }

    pub fn new(keyring: KeyringTokenStore, file: FileTokenStore) -> Self {
        Self {
            keyring,
            file,
            active: RwLock::new(ActiveBackend::Keyring),
        }
    }

    fn set_active(&self, backend: ActiveBackend) {
        if let Ok(mut guard) = self.active.write() {
            *guard = backend;
        }
    }

    fn active_backend(&self) -> ActiveBackend {
        self.active
            .read()
            .map(|g| *g)
            .unwrap_or(ActiveBackend::Keyring)
    }
}

impl TokenStore for HybridTokenStore {
    fn load(&self) -> Result<Option<TokenBundle>, AppError> {
        match self.keyring.load() {
            Ok(Some(bundle)) => {
                self.set_active(ActiveBackend::Keyring);
                Ok(Some(bundle))
            }
            Ok(None) => {
                // If keyring returned empty, check whether a fallback file exists from a prior session.
                if let Some(bundle) = self.file.load()? {
                    self.set_active(ActiveBackend::FileFallback);
                    return Ok(Some(bundle));
                }
                self.set_active(ActiveBackend::Keyring);
                Ok(None)
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    fallback_path = %self.file.path().display(),
                    "OS keyring unavailable; falling back to 0600 file token store"
                );
                self.set_active(ActiveBackend::FileFallback);
                self.file.load()
            }
        }
    }

    fn save(&self, bundle: &TokenBundle) -> Result<(), AppError> {
        match self.keyring.save(bundle) {
            Ok(()) => {
                self.set_active(ActiveBackend::Keyring);
                // Best-effort cleanup of any stale fallback file so keyring remains single source of truth.
                if let Err(err) = self.file.delete() {
                    tracing::debug!(error = %err, "Failed to remove stale fallback token file");
                }
                Ok(())
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    fallback_path = %self.file.path().display(),
                    "Failed to store tokens in OS keyring; falling back to 0600 file token store"
                );
                self.set_active(ActiveBackend::FileFallback);
                self.file.save(bundle)
            }
        }
    }

    fn delete(&self) -> Result<(), AppError> {
        let mut keyring_err: Option<AppError> = None;
        if let Err(err) = self.keyring.delete() {
            tracing::warn!(
                error = %err,
                "Failed to delete tokens from OS keyring; clearing file fallback as well"
            );
            self.set_active(ActiveBackend::FileFallback);
            keyring_err = Some(err);
        }

        self.file.delete()?;

        // Only fail if keyring failed AND there wasn't a fallback file cleanly managed;
        // if keyring simply isn't available on headless systems, deleting the fallback file succeeds.
        if let Some(err) = keyring_err {
            tracing::debug!(error = %err, "Ignoring keyring delete failure after clearing fallback file");
        }
        Ok(())
    }

    fn backend_description(&self) -> String {
        match self.active_backend() {
            ActiveBackend::Keyring => self.keyring.backend_description(),
            ActiveBackend::FileFallback => {
                format!("{} (fallback)", self.file.backend_description())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static STORE_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_token_path() -> PathBuf {
        let id = STORE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("s247-store-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir.join("tokens.json")
    }

    fn sample_bundle(expires_at: DateTime<Utc>) -> TokenBundle {
        TokenBundle {
            access_token: "access-123".to_string(),
            refresh_token: "refresh-456".to_string(),
            expires_at,
            dc: DataCenter::Com,
            scopes: vec!["Site24x7.Admin.Read".to_string()],
        }
    }

    #[test]
    fn token_expiry_buffer_edge_cases() {
        let now = Utc::now();

        // Fresh token well outside the 60s buffer
        let fresh = sample_bundle(now + Duration::seconds(300));
        assert!(!fresh.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS));

        // Inside the 60s safety buffer (e.g. 30s remaining) -> treated as expired
        let inside_buffer = sample_bundle(now + Duration::seconds(30));
        assert!(inside_buffer.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS));

        // Already expired
        let expired = sample_bundle(now - Duration::seconds(10));
        assert!(expired.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS));
    }

    #[test]
    fn file_token_store_roundtrip_and_permissions() {
        let path = temp_token_path();
        let store = FileTokenStore::new(path.clone());

        // Initially absent
        assert!(store.load().expect("initial load").is_none());

        let bundle = sample_bundle(Utc::now() + Duration::seconds(3600));
        store.save(&bundle).expect("save bundle");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = store.load().expect("load bundle").expect("some bundle");
        assert_eq!(loaded, bundle);

        store.delete().expect("delete bundle");
        assert!(store.load().expect("load after delete").is_none());

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }
}
