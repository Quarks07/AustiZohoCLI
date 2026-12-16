use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use directories::{BaseDirs, ProjectDirs};
use reqwest::header::{CONTENT_TYPE, HeaderMap, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::api::mock_data;
use crate::api::models::{ApiEnvelope, RawMonitorConfig};
use crate::auth::AuthManager;
use crate::config::write_secret_file;
use crate::error::AppError;

pub const MONITORS_CACHE_TTL_SECS: u64 = 300;
pub const FLEET_DISK_CACHE_TTL_SECS: u64 = 30;
const SITE24X7_ACCEPT_HEADER: &str = "application/json; version=2.0";
const MAX_RATE_LIMIT_RETRIES: u32 = 3;
const MAX_TRANSPORT_RETRIES: u32 = 2;
const DEFAULT_RETRY_BASE_MS: u64 = 500;
const MAX_RETRY_DELAY_SECS: u64 = 30;

/// Execution backend for `Site24x7Client`.
#[derive(Clone)]
pub enum BackendMode {
    Live {
        auth: Arc<AuthManager>,
        interactive: bool,
        base_url: String,
        http: Arc<OnceLock<reqwest::Client>>,
    },
    Mock,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskMonitorsCache {
    cached_at_unix_secs: u64,
    monitors: Vec<RawMonitorConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiskFleetCache<T> {
    cached_at_unix_secs: u64,
    fetched_at: DateTime<Utc>,
    payload: T,
}

#[derive(Debug, Clone)]
struct MemoryMonitorsCache {
    cached_at_unix_secs: u64,
    monitors: Vec<RawMonitorConfig>,
}

/// Quota-conscious Site24x7 API v2.0 client supporting both Live OAuth calls and offline Mock fixtures.
#[derive(Clone)]
pub struct Site24x7Client {
    mode: BackendMode,
    memory_cache: Arc<RwLock<Option<MemoryMonitorsCache>>>,
    disk_cache_path: Option<PathBuf>,
    disk_cache_dir: Option<PathBuf>,
    bypass_disk_cache: bool,
    retry_base_delay: Duration,
}

/// Builds a shared `reqwest::Client` using `rustls` + embedded `webpki-roots` (skipping OS
/// Keychain root-cert scans on startup), HTTP/2 ALPN multiplexing, `gzip`/`brotli`, and `tcp_nodelay`.
pub fn build_http_client() -> Result<reqwest::Client, AppError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| AppError::Config(format!("TLS config init failed: {e}")))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .user_agent(concat!("s247/", env!("CARGO_PKG_VERSION")))
        .tcp_nodelay(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .build()?)
}

fn default_cache_dir() -> Option<PathBuf> {
    if let Some(base) = BaseDirs::new() {
        return Some(base.home_dir().join(".cache").join("s247"));
    }
    ProjectDirs::from("com", "s247", "s247").map(|dirs| dirs.cache_dir().to_path_buf())
}

impl Site24x7Client {
    /// Creates a new `Site24x7Client` in Live mode using `~/.cache/s247/` (or OS cache dir).
    pub fn live(
        auth: Arc<AuthManager>,
        base_url: impl Into<String>,
        interactive: bool,
    ) -> Result<Self, AppError> {
        let disk_cache_dir = default_cache_dir();
        let disk_cache_path = disk_cache_dir
            .as_ref()
            .map(|dir| dir.join("monitors_cache.json"));

        Ok(Self {
            mode: BackendMode::Live {
                auth,
                interactive,
                base_url: base_url.into().trim_end_matches('/').to_string(),
                http: Arc::new(OnceLock::new()),
            },
            memory_cache: Arc::new(RwLock::new(None)),
            disk_cache_path,
            disk_cache_dir,
            bypass_disk_cache: false,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_MS),
        })
    }

    /// Creates a Live client with an explicit cache path (or `None` to disable disk caching in tests).
    pub fn live_with_cache_path(
        auth: Arc<AuthManager>,
        base_url: impl Into<String>,
        interactive: bool,
        disk_cache_path: Option<PathBuf>,
    ) -> Result<Self, AppError> {
        let disk_cache_dir = disk_cache_path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf));

        Ok(Self {
            mode: BackendMode::Live {
                auth,
                interactive,
                base_url: base_url.into().trim_end_matches('/').to_string(),
                http: Arc::new(OnceLock::new()),
            },
            memory_cache: Arc::new(RwLock::new(None)),
            disk_cache_path,
            disk_cache_dir,
            bypass_disk_cache: false,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_MS),
        })
    }

    /// Creates an offline Mock client backed by embedded Site24x7 v2.0 JSON fixtures.
    pub fn mock() -> Self {
        Self {
            mode: BackendMode::Mock,
            memory_cache: Arc::new(RwLock::new(None)),
            disk_cache_path: None,
            disk_cache_dir: None,
            bypass_disk_cache: false,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_MS),
        }
    }

    /// Bypasses disk cache reads (`--refresh`) while still refreshing cached values on write.
    pub fn with_bypass_disk_cache(mut self, bypass: bool) -> Self {
        self.bypass_disk_cache = bypass;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_retry_base_delay(mut self, delay: Duration) -> Self {
        self.retry_base_delay = delay;
        self
    }

    pub fn is_mock(&self) -> bool {
        matches!(self.mode, BackendMode::Mock)
    }

    fn cache_scope_slug(&self) -> String {
        match &self.mode {
            BackendMode::Mock => "mock".to_string(),
            BackendMode::Live { base_url, .. } => base_url
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect(),
        }
    }

    /// Reads a non-secret fleet API response from the local 30-second disk cache (Live mode only).
    pub(crate) fn read_fleet_disk_cache<T: DeserializeOwned>(
        &self,
        key: &str,
        ttl_secs: u64,
    ) -> Option<(T, DateTime<Utc>)> {
        if self.is_mock() || self.bypass_disk_cache {
            return None;
        }
        let dir = self.disk_cache_dir.as_ref()?;
        let path = dir.join(format!("{key}_{}.json", self.cache_scope_slug()));
        let raw = fs::read(path).ok()?;
        let parsed: DiskFleetCache<T> = serde_json::from_slice(&raw).ok()?;
        let now = unix_now_secs();
        if now.saturating_sub(parsed.cached_at_unix_secs) < ttl_secs {
            Some((parsed.payload, parsed.fetched_at))
        } else {
            None
        }
    }

    /// Persists a non-secret fleet API response to the local disk cache (`0700` dir, `0600` file).
    pub(crate) fn write_fleet_disk_cache<T: Serialize>(
        &self,
        key: &str,
        payload: &T,
        fetched_at: DateTime<Utc>,
    ) {
        if self.is_mock() {
            return;
        }
        let Some(ref dir) = self.disk_cache_dir else {
            return;
        };
        if let Err(err) = ensure_private_cache_dir(dir) {
            tracing::debug!(error = %err, "Failed to create private cache directory");
            return;
        }
        let path = dir.join(format!("{key}_{}.json", self.cache_scope_slug()));
        let entry = DiskFleetCache {
            cached_at_unix_secs: unix_now_secs(),
            fetched_at,
            payload,
        };
        if let Ok(bytes) = serde_json::to_vec(&entry)
            && let Err(err) = write_private_cache_file(&path, &bytes)
        {
            tracing::debug!(error = %err, path = %path.display(), "Failed to persist fleet disk cache");
        }
    }

    /// Performs an authenticated `GET` request (or routes to mock JSON fixtures) and unwraps
    /// the Site24x7 v2.0 `{"code": 0, "message": "success", "data": ...}` envelope.
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, AppError> {
        let raw_json = match &self.mode {
            BackendMode::Mock => mock_data::response_for_path(path)?.to_string(),
            BackendMode::Live { .. } => self.send_live_request(Method::GET, path, None).await?,
        };

        parse_envelope(&raw_json)
    }

    /// Performs an authenticated `POST` JSON request (or returns simulated mock payload in `--mock` mode).
    pub async fn post_json<T: DeserializeOwned, B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, AppError> {
        let body_val = serde_json::to_value(body)?;
        let raw_json = match &self.mode {
            BackendMode::Mock => mock_data::write_response_for_path("POST", path, Some(&body_val))?,
            BackendMode::Live { .. } => {
                self.send_live_request(Method::POST, path, Some(&body_val))
                    .await?
            }
        };

        parse_envelope(&raw_json)
    }

    /// Performs an authenticated `PUT` JSON request (or returns simulated mock payload in `--mock` mode).
    pub async fn put_json<T: DeserializeOwned, B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, AppError> {
        let body_val = serde_json::to_value(body)?;
        let raw_json = match &self.mode {
            BackendMode::Mock => mock_data::write_response_for_path("PUT", path, Some(&body_val))?,
            BackendMode::Live { .. } => {
                self.send_live_request(Method::PUT, path, Some(&body_val))
                    .await?
            }
        };
        self.invalidate_monitors_metadata_cache();

        parse_envelope(&raw_json)
    }

    /// Performs an authenticated `DELETE` request (or returns simulated mock payload in `--mock` mode).
    pub async fn delete_json<T: DeserializeOwned>(&self, path: &str) -> Result<T, AppError> {
        let raw_json = match &self.mode {
            BackendMode::Mock => mock_data::write_response_for_path("DELETE", path, None)?,
            BackendMode::Live { .. } => self.send_live_request(Method::DELETE, path, None).await?,
        };
        self.invalidate_monitors_metadata_cache();

        parse_envelope(&raw_json)
    }

    /// Executes an arbitrary HTTP request with optional custom headers (e.g. `zaaid`), returning
    /// `(status_code, body)` cleanly so the Account Compatibility Alert engine can inspect 4xx/5xx payloads.
    pub async fn request_raw(
        &self,
        method_str: &str,
        path: &str,
        body: Option<&serde_json::Value>,
        extra_headers: &[(&str, &str)],
    ) -> Result<(u16, String), AppError> {
        let method = Method::from_bytes(method_str.trim().to_ascii_uppercase().as_bytes())
            .map_err(|e| {
                AppError::InvalidArgument(format!("Invalid HTTP method '{method_str}': {e}"))
            })?;

        match &self.mode {
            BackendMode::Mock => {
                if method == Method::GET {
                    match mock_data::response_for_path(path) {
                        Ok(payload) => Ok((200, payload.to_string())),
                        Err(AppError::ApiError { code, message }) => Ok((
                            404,
                            serde_json::json!({"error_code": code, "message": message}).to_string(),
                        )),
                        Err(AppError::ResourceNotFound(msg)) => Ok((
                            404,
                            serde_json::json!({"error_code": 1002, "message": msg}).to_string(),
                        )),
                        Err(e) => Err(e),
                    }
                } else {
                    let payload = mock_data::write_response_for_path(method.as_str(), path, body)?;
                    Ok((200, payload))
                }
            }
            BackendMode::Live { .. } => {
                if matches!(
                    method,
                    Method::POST | Method::PUT | Method::DELETE | Method::PATCH
                ) {
                    self.invalidate_monitors_metadata_cache();
                }
                self.send_live_request_core(method, path, body, extra_headers, false)
                    .await
            }
        }
    }

    /// Clears the cached `/monitors` metadata and fleet disk cache (e.g. after updating monitor action mappings).
    pub fn invalidate_monitors_metadata_cache(&self) {
        if let Ok(mut guard) = self.memory_cache.write() {
            *guard = None;
        }
        if let Some(ref cache_path) = self.disk_cache_path {
            let _ = fs::remove_file(cache_path);
        }
        if let Some(ref dir) = self.disk_cache_dir {
            let slug = self.cache_scope_slug();
            let _ = fs::remove_file(dir.join(format!("current_status_{slug}.json")));
            let _ = fs::remove_file(dir.join(format!("monitor_groups_{slug}.json")));
        }
    }

    async fn send_live_request(
        &self,
        method: Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<String, AppError> {
        let (_, body) = self
            .send_live_request_core(method, path, body, &[], true)
            .await?;
        Ok(body)
    }

    async fn send_live_request_core(
        &self,
        method: Method,
        path: &str,
        body: Option<&serde_json::Value>,
        extra_headers: &[(&str, &str)],
        fail_on_non_success: bool,
    ) -> Result<(u16, String), AppError> {
        let BackendMode::Live {
            auth,
            interactive,
            base_url,
            http,
        } = &self.mode
        else {
            unreachable!("send_live_request_core called in Mock mode");
        };

        let http = match http.get() {
            Some(client) => client,
            None => {
                let built = build_http_client()?;
                http.get_or_init(|| built)
            }
        };

        let mut token = auth.ensure_valid_token(*interactive).await?;
        let normalized_path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        let url = format!("{base_url}{normalized_path}");
        let is_write = matches!(
            method,
            Method::POST | Method::PUT | Method::DELETE | Method::PATCH
        );
        let mut retries_429: u32 = 0;
        let mut retries_transport: u32 = 0;
        let mut refreshed_once = false;

        loop {
            tracing::debug!(method = %method, url = %url, "Sending Site24x7 API request");

            let mut req = http
                .request(method.clone(), &url)
                .header("Accept", SITE24X7_ACCEPT_HEADER)
                .header(
                    "Authorization",
                    format!("Zoho-oauthtoken {}", token.access_token),
                );

            for (hk, hv) in extra_headers {
                if !hk.trim().is_empty() && !hv.trim().is_empty() {
                    req = req.header(*hk, *hv);
                }
            }

            if let Some(json_body) = body {
                let payload_bytes = serde_json::to_vec(json_body)?;
                req = req
                    .header("Content-Type", "application/json;charset=UTF-8")
                    .body(payload_bytes);
            }

            let response = match req.send().await {
                Ok(resp) => resp,
                Err(err)
                    if method == Method::GET
                        && retries_transport < MAX_TRANSPORT_RETRIES
                        && (err.is_connect() || err.is_timeout() || err.is_request()) =>
                {
                    retries_transport += 1;
                    let wait = self
                        .retry_base_delay
                        .min(Duration::from_millis(250))
                        .saturating_mul(retries_transport);
                    tracing::warn!(
                        path = %normalized_path,
                        attempt = retries_transport,
                        error = %err,
                        "Transient HTTP GET transport error; retrying"
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            let status = response.status();
            let headers = response.headers().clone();
            let resp_body = match response.text().await {
                Ok(txt) => txt,
                Err(err) if method == Method::GET && retries_transport < MAX_TRANSPORT_RETRIES => {
                    retries_transport += 1;
                    let wait = self
                        .retry_base_delay
                        .min(Duration::from_millis(250))
                        .saturating_mul(retries_transport);
                    tracing::warn!(
                        path = %normalized_path,
                        attempt = retries_transport,
                        error = %err,
                        "Transient HTTP GET body read error; retrying"
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            tracing::trace!(path = %normalized_path, status = %status, body = %resp_body, "Site24x7 API raw response");

            if status == StatusCode::TOO_MANY_REQUESTS {
                if retries_429 < MAX_RATE_LIMIT_RETRIES {
                    let backoff = parse_retry_after(&headers).unwrap_or_else(|| {
                        let factor = 1u64 << retries_429;
                        self.retry_base_delay
                            .saturating_mul(u32::try_from(factor).unwrap_or(u32::MAX))
                    });
                    let wait = backoff.min(Duration::from_secs(MAX_RETRY_DELAY_SECS));
                    retries_429 += 1;
                    tracing::warn!(
                        path = %normalized_path,
                        attempt = retries_429,
                        wait_ms = wait.as_millis(),
                        "Site24x7 HTTP 429 rate limited; backing off before retry"
                    );
                    tokio::time::sleep(wait).await;
                    continue;
                }
                if fail_on_non_success {
                    return Err(AppError::RateLimited(resp_body));
                }
                return Ok((status.as_u16(), resp_body));
            }

            if status == StatusCode::UNAUTHORIZED
                && !refreshed_once
                && !is_html_unauthorized_page(&headers, &resp_body)
                && !is_scope_unauthorized(&resp_body)
            {
                refreshed_once = true;
                tracing::info!(
                    path = %normalized_path,
                    "Site24x7 returned HTTP 401; refreshing Zoho OAuth token and retrying once"
                );
                token = auth.refresh_if_stale(&token.access_token).await?;
                continue;
            }

            if !fail_on_non_success {
                return Ok((status.as_u16(), resp_body));
            }

            if is_write && matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
                return Err(AppError::InsufficientWriteScope {
                    status: status.as_u16(),
                    path: normalized_path,
                    dc: token.dc,
                    body: resp_body,
                });
            }
            if status == StatusCode::NOT_FOUND {
                return Err(AppError::ResourceNotFound(format!(
                    "Endpoint or resource not found: {normalized_path}"
                )));
            }
            if !status.is_success() {
                return Err(AppError::HttpStatus {
                    status: status.as_u16(),
                    body: resp_body,
                });
            }

            return Ok((status.as_u16(), resp_body));
        }
    }

    /// Fetches `/api/monitors` metadata using the 5-minute memory + disk cache to preserve API quota.
    pub async fn get_monitors_metadata_cached(&self) -> Result<Vec<RawMonitorConfig>, AppError> {
        let now = unix_now_secs();

        if let Ok(guard) = self.memory_cache.read()
            && let Some(cached) = guard.as_ref()
            && now.saturating_sub(cached.cached_at_unix_secs) < MONITORS_CACHE_TTL_SECS
        {
            tracing::debug!(
                count = cached.monitors.len(),
                "Using in-memory monitors metadata cache"
            );
            return Ok(cached.monitors.clone());
        }

        if let Some(ref cache_path) = self.disk_cache_path
            && !self.bypass_disk_cache
            && let Some(disk_cached) = read_disk_cache(cache_path, now)
        {
            tracing::debug!(
                path = %cache_path.display(),
                count = disk_cached.len(),
                "Using disk monitors metadata cache"
            );
            if let Ok(mut guard) = self.memory_cache.write() {
                *guard = Some(MemoryMonitorsCache {
                    cached_at_unix_secs: now,
                    monitors: disk_cached.clone(),
                });
            }
            return Ok(disk_cached);
        }

        let monitors: Vec<RawMonitorConfig> = self.get("/monitors").await?;

        if let Ok(mut guard) = self.memory_cache.write() {
            *guard = Some(MemoryMonitorsCache {
                cached_at_unix_secs: now,
                monitors: monitors.clone(),
            });
        }

        if let Some(ref cache_path) = self.disk_cache_path {
            let payload = DiskMonitorsCache {
                cached_at_unix_secs: now,
                monitors: monitors.clone(),
            };
            if let Ok(bytes) = serde_json::to_vec(&payload) {
                if let Some(parent) = cache_path.parent() {
                    let _ = ensure_private_cache_dir(parent);
                }
                if let Err(err) = write_secret_file(cache_path, &bytes) {
                    tracing::debug!(error = %err, "Failed to persist monitors metadata cache");
                }
            }
        }

        Ok(monitors)
    }
}

/// Parses and unwraps the Site24x7 JSON envelope `{"code": 0, "message": "...", "data": ...}`.
pub fn parse_envelope<T: DeserializeOwned>(raw_json: &str) -> Result<T, AppError> {
    let envelope: ApiEnvelope<serde_json::Value> = serde_json::from_str(raw_json)?;
    if envelope.code != 0 {
        let msg_lower = envelope.message.to_ascii_lowercase();
        if msg_lower.contains("rate limit") || msg_lower.contains("quota") {
            return Err(AppError::RateLimited(format!(
                "code {}: {}",
                envelope.code, envelope.message
            )));
        }
        return Err(AppError::ApiError {
            code: envelope.code,
            message: envelope.message,
        });
    }

    let data = envelope.data.unwrap_or(serde_json::Value::Null);
    Ok(serde_json::from_value(data)?)
}

fn ensure_private_cache_dir(dir: &Path) -> Result<(), AppError> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn write_private_cache_file(path: &Path, contents: &[u8]) -> Result<(), AppError> {
    use std::io::Write;

    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(contents)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }

    #[cfg(not(unix))]
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.write_all(contents)?;
    }

    Ok(())
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn read_disk_cache(path: &PathBuf, now_secs: u64) -> Option<Vec<RawMonitorConfig>> {
    if !path.exists() {
        return None;
    }
    let raw = fs::read(path).ok()?;
    let parsed: DiskMonitorsCache = serde_json::from_slice(&raw).ok()?;
    if now_secs.saturating_sub(parsed.cached_at_unix_secs) < MONITORS_CACHE_TTL_SECS {
        Some(parsed.monitors)
    } else {
        None
    }
}

fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let raw = headers.get(RETRY_AFTER)?.to_str().ok()?.trim();
    if let Ok(secs) = raw.parse::<u64>() {
        return Some(Duration::from_secs(secs.min(MAX_RETRY_DELAY_SECS)));
    }
    if let Ok(secs_f) = raw.parse::<f64>()
        && secs_f.is_finite()
        && secs_f >= 0.0
    {
        return Some(Duration::from_secs_f64(
            secs_f.min(MAX_RETRY_DELAY_SECS as f64),
        ));
    }
    None
}

fn is_html_unauthorized_page(headers: &HeaderMap, body: &str) -> bool {
    let ct_html = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));
    if ct_html {
        return true;
    }
    let trimmed = body.trim_start();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<!doctype html")
        || lower.starts_with("<html")
        || (lower.contains("unauthorized access") && lower.contains('<'))
}

fn is_scope_unauthorized(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error_code")
                .or_else(|| v.get("code"))
                .and_then(|c| c.as_i64())
        })
        == Some(1121)
}
