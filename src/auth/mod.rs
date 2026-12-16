pub mod oauth;
pub mod store;

use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::config::{AppConfig, DataCenter, mask_secret};
use crate::error::AppError;

use self::oauth::{refresh_access_token, refresh_access_token_at_url, run_browser_oauth_flow};
use self::store::{HybridTokenStore, TOKEN_EXPIRY_BUFFER_SECS, TokenBundle, TokenStore};

/// Active bearer token ready for Site24x7 API calls.
#[derive(Debug, Clone)]
pub struct ValidToken {
    pub access_token: String,
    pub dc: DataCenter,
    pub expires_at: DateTime<Utc>,
}

impl From<&TokenBundle> for ValidToken {
    fn from(bundle: &TokenBundle) -> Self {
        Self {
            access_token: bundle.access_token.clone(),
            dc: bundle.dc,
            expires_at: bundle.expires_at,
        }
    }
}

/// Safe, secret-free summary of current authentication and configuration state.
#[derive(Debug, Clone, Serialize)]
pub struct AuthStatus {
    pub config_path: String,
    pub dc: DataCenter,
    pub api_base_url: String,
    pub accounts_base_url: String,
    pub client_id_masked: Option<String>,
    pub client_secret_configured: bool,
    pub token_backend: String,
    pub token_stored: bool,
    pub token_dc: Option<DataCenter>,
    pub expires_at: Option<DateTime<Utc>>,
    pub remaining_ttl_seconds: Option<i64>,
    pub token_expired: Option<bool>,
    pub scopes: Vec<String>,
}

/// Coordinates token caching, refresh, interactive login, logout, and status reporting.
pub struct AuthManager {
    config: AppConfig,
    store: Box<dyn TokenStore>,
    http: std::sync::OnceLock<reqwest::Client>,
    memory_bundle: std::sync::RwLock<Option<TokenBundle>>,
    refresh_lock: tokio::sync::Mutex<()>,
    #[cfg(test)]
    token_url_override: Option<String>,
}

impl AuthManager {
    /// Creates an `AuthManager` using the default `HybridTokenStore` (OS keyring with 0600 file fallback).
    pub fn new(config: AppConfig) -> Result<Self, AppError> {
        let store = HybridTokenStore::default_store()?;
        Self::with_store(config, Box::new(store))
    }

    /// Creates an `AuthManager` with an explicit `TokenStore` implementation (useful for testing).
    pub fn with_store(config: AppConfig, store: Box<dyn TokenStore>) -> Result<Self, AppError> {
        Ok(Self {
            config,
            store,
            http: std::sync::OnceLock::new(),
            memory_bundle: std::sync::RwLock::new(None),
            refresh_lock: tokio::sync::Mutex::new(()),
            #[cfg(test)]
            token_url_override: None,
        })
    }

    /// Returns a cached non-expired token from RAM without any OS Keychain/file IPC, if present.
    pub fn try_cached_valid_token(&self) -> Option<ValidToken> {
        let guard = self.memory_bundle.read().ok()?;
        let bundle = guard.as_ref()?;
        if !bundle.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS) {
            Some(ValidToken::from(bundle))
        } else {
            None
        }
    }

    /// Blocking Keychain/store load populating the process-wide in-memory token cache.
    pub fn preload_bundle_blocking(&self) -> Result<Option<TokenBundle>, AppError> {
        if let Ok(guard) = self.memory_bundle.read()
            && let Some(ref b) = *guard
            && !b.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS)
        {
            return Ok(Some(b.clone()));
        }
        let loaded = self.store.load()?;
        if let Ok(mut guard) = self.memory_bundle.write() {
            *guard = loaded.clone();
        }
        Ok(loaded)
    }

    fn set_memory_bundle(&self, bundle: Option<TokenBundle>) {
        if let Ok(mut guard) = self.memory_bundle.write() {
            *guard = bundle;
        }
    }

    fn http_client(&self) -> Result<&reqwest::Client, AppError> {
        if let Some(client) = self.http.get() {
            return Ok(client);
        }
        let client = crate::api::client::build_http_client()?;
        Ok(self.http.get_or_init(|| client))
    }

    #[cfg(test)]
    pub(crate) fn with_token_url_override(mut self, url: impl Into<String>) -> Self {
        self.token_url_override = Some(url.into());
        self
    }

    /// Returns a valid access token while strictly respecting Zoho's token limits:
    /// - Reuses cached RAM/store tokens whenever valid outside the 60-second safety buffer.
    /// - Refreshes via the stored refresh token only when expired or inside the buffer (under `refresh_lock`).
    /// - Initiates interactive OAuth login only if `interactive == true` and no token exists.
    pub async fn ensure_valid_token(&self, interactive: bool) -> Result<ValidToken, AppError> {
        if let Some(valid) = self.try_cached_valid_token() {
            return Ok(valid);
        }

        if let Some(bundle) = self.preload_bundle_blocking()? {
            if !bundle.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS) {
                tracing::debug!(
                    dc = %bundle.dc,
                    remaining_secs = bundle.remaining_ttl_secs(),
                    "Reusing cached access token"
                );
                return Ok(ValidToken::from(&bundle));
            }

            if !bundle.refresh_token.trim().is_empty() {
                let _guard = self.refresh_lock.lock().await;
                if let Some(valid) = self.try_cached_valid_token() {
                    return Ok(valid);
                }
                let latest = self.preload_bundle_blocking()?.unwrap_or(bundle);
                if !latest.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS) {
                    return Ok(ValidToken::from(&latest));
                }
                tracing::info!(dc = %latest.dc, "Cached access token expired or within buffer; refreshing");
                let refreshed = self.do_refresh(&latest).await?;
                self.store.save(&refreshed)?;
                self.set_memory_bundle(Some(refreshed.clone()));
                return Ok(ValidToken::from(&refreshed));
            }
        }

        if !interactive {
            return Err(AppError::NotAuthenticated);
        }

        eprintln!("Authentication required. Starting Zoho OAuth 2.0 login flow...");
        let bundle = self.login(false).await?;
        Ok(ValidToken::from(&bundle))
    }

    /// Runs the interactive Zoho OAuth 2.0 Authorization Code flow and persists the resulting tokens.
    pub async fn login(&self, no_browser: bool) -> Result<TokenBundle, AppError> {
        let http = self.http_client()?;
        let bundle = run_browser_oauth_flow(http, &self.config, no_browser).await?;
        self.store.save(&bundle)?;
        self.set_memory_bundle(Some(bundle.clone()));
        Ok(bundle)
    }

    /// Forces an access token refresh using the stored refresh token.
    pub async fn force_refresh(&self) -> Result<TokenBundle, AppError> {
        let _guard = self.refresh_lock.lock().await;
        let existing = self.store.load()?.ok_or(AppError::NotAuthenticated)?;
        let refreshed = self.do_refresh(&existing).await?;
        self.store.save(&refreshed)?;
        self.set_memory_bundle(Some(refreshed.clone()));
        Ok(refreshed)
    }

    /// Refreshes the token once after an unexpected HTTP 401, skipping duplicate refreshes
    /// if a concurrent caller already rotated past `failed_access_token`.
    pub async fn refresh_if_stale(
        &self,
        failed_access_token: &str,
    ) -> Result<ValidToken, AppError> {
        let _guard = self.refresh_lock.lock().await;
        let existing = self.store.load()?.ok_or(AppError::NotAuthenticated)?;
        if existing.access_token != failed_access_token
            && !existing.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS)
        {
            self.set_memory_bundle(Some(existing.clone()));
            return Ok(ValidToken::from(&existing));
        }
        let refreshed = self.do_refresh(&existing).await?;
        self.store.save(&refreshed)?;
        self.set_memory_bundle(Some(refreshed.clone()));
        Ok(ValidToken::from(&refreshed))
    }

    async fn do_refresh(&self, existing: &TokenBundle) -> Result<TokenBundle, AppError> {
        let http = self.http_client()?;
        #[cfg(test)]
        if let Some(ref url) = self.token_url_override {
            let (client_id, client_secret) = self.config.require_client_credentials()?;
            return refresh_access_token_at_url(http, url, client_id, client_secret, existing)
                .await;
        }
        let _ = refresh_access_token_at_url;
        refresh_access_token(http, &self.config, existing).await
    }

    /// Alias for `force_refresh` matching standard auth lifecycle naming.
    pub async fn refresh(&self) -> Result<TokenBundle, AppError> {
        self.force_refresh().await
    }

    /// Deletes stored tokens from all configured backends.
    pub fn logout(&self) -> Result<(), AppError> {
        self.set_memory_bundle(None);
        self.store.delete()
    }

    /// Inspects configuration and token store state without exposing secrets or raw tokens.
    pub fn status(&self) -> Result<AuthStatus, AppError> {
        let bundle = self.store.load()?;
        let config_path = AppConfig::config_file_path()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "<unknown>".to_string());

        let client_id_masked = self
            .config
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(mask_secret);
        let client_secret_configured = self
            .config
            .client_secret
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());

        let active_dc = self.config.dc;

        let (token_stored, token_dc, expires_at, remaining_ttl_seconds, token_expired, scopes) =
            match bundle {
                Some(b) => {
                    let ttl = b.remaining_ttl_secs();
                    let expired = b.is_expired_with_buffer(TOKEN_EXPIRY_BUFFER_SECS);
                    (
                        true,
                        Some(b.dc),
                        Some(b.expires_at),
                        Some(ttl),
                        Some(expired),
                        b.scopes,
                    )
                }
                None => (false, None, None, None, None, self.config.scopes.clone()),
            };

        Ok(AuthStatus {
            config_path,
            dc: active_dc,
            api_base_url: active_dc.api_base_url().to_string(),
            accounts_base_url: active_dc.accounts_base_url().to_string(),
            client_id_masked,
            client_secret_configured,
            token_backend: self.store.backend_description(),
            token_stored,
            token_dc,
            expires_at,
            remaining_ttl_seconds,
            token_expired,
            scopes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use std::sync::Mutex;

    struct MemoryTokenStore {
        bundle: Mutex<Option<TokenBundle>>,
    }

    impl MemoryTokenStore {
        fn new(initial: Option<TokenBundle>) -> Self {
            Self {
                bundle: Mutex::new(initial),
            }
        }
    }

    impl TokenStore for MemoryTokenStore {
        fn load(&self) -> Result<Option<TokenBundle>, AppError> {
            Ok(self.bundle.lock().expect("lock").clone())
        }

        fn save(&self, bundle: &TokenBundle) -> Result<(), AppError> {
            *self.bundle.lock().expect("lock") = Some(bundle.clone());
            Ok(())
        }

        fn delete(&self) -> Result<(), AppError> {
            *self.bundle.lock().expect("lock") = None;
            Ok(())
        }

        fn backend_description(&self) -> String {
            "memory-test".to_string()
        }
    }

    #[tokio::test]
    async fn ensure_valid_token_reuses_fresh_cached_token() {
        let fresh = TokenBundle {
            access_token: "cached-access".to_string(),
            refresh_token: "cached-refresh".to_string(),
            expires_at: Utc::now() + Duration::seconds(1800),
            dc: DataCenter::Com,
            scopes: vec!["Site24x7.Admin.Read".to_string()],
        };
        let store = MemoryTokenStore::new(Some(fresh));
        let manager =
            AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("create manager");

        let token = manager
            .ensure_valid_token(false)
            .await
            .expect("should reuse cached token");
        assert_eq!(token.access_token, "cached-access");
        assert_eq!(token.dc, DataCenter::Com);
    }

    #[tokio::test]
    async fn ensure_valid_token_non_interactive_errors_when_unauthenticated() {
        let store = MemoryTokenStore::new(None);
        let manager =
            AuthManager::with_store(AppConfig::default(), Box::new(store)).expect("create manager");

        let err = manager
            .ensure_valid_token(false)
            .await
            .expect_err("must return NotAuthenticated");
        assert!(matches!(err, AppError::NotAuthenticated));
    }

    #[test]
    fn auth_status_masks_client_id_and_never_exposes_tokens() {
        let bundle = TokenBundle {
            access_token: "super-secret-access-token".to_string(),
            refresh_token: "super-secret-refresh-token".to_string(),
            expires_at: Utc::now() + Duration::seconds(900),
            dc: DataCenter::Eu,
            scopes: vec!["Site24x7.Admin.Read".to_string()],
        };
        let cfg = AppConfig {
            client_id: Some("1000.ABCDEFGH123456".to_string()),
            client_secret: Some("super-secret-client-secret".to_string()),
            dc: DataCenter::Eu,
            ..Default::default()
        };
        let store = MemoryTokenStore::new(Some(bundle));
        let manager = AuthManager::with_store(cfg, Box::new(store)).expect("create manager");

        let status = manager.status().expect("status");
        let serialized = serde_json::to_string(&status).expect("serialize status");
        assert!(!serialized.contains("super-secret-access-token"));
        assert!(!serialized.contains("super-secret-refresh-token"));
        assert!(!serialized.contains("super-secret-client-secret"));
        assert_eq!(status.client_id_masked.as_deref(), Some("1000.A...3456"));
        assert!(status.client_secret_configured);
        assert!(status.token_stored);
        assert_eq!(status.token_dc, Some(DataCenter::Eu));
    }
}
