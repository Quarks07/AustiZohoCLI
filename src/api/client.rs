use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use directories::{BaseDirs, ProjectDirs};
use reqwest::header::{CONTENT_TYPE, HeaderMap, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use crate::api::mock_data;
use crate::api::models::RawMonitorConfig;
use crate::auth::{AuthManager, ValidToken};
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

/// Borrowing twin of [`DiskMonitorsCache`] that serializes to the same JSON without
/// cloning the monitor list.
#[derive(Serialize)]
struct DiskMonitorsCacheRef<'a> {
    cached_at_unix_secs: u64,
    monitors: &'a [RawMonitorConfig],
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
    monitors: Arc<Vec<RawMonitorConfig>>,
}

#[derive(Debug, Clone)]
struct CachedRawGet {
    outcome: Result<(u16, String), CoalescedError>,
    inserted_at: Instant,
}

#[derive(Debug, Clone)]
enum CoalescedError {
    NotAuthenticated,
    ResourceNotFound(String),
    RateLimited(String),
    HttpStatus { status: u16, body: String },
    Message(String),
}

impl CoalescedError {
    fn from_app(err: &AppError) -> Self {
        match err {
            AppError::NotAuthenticated => Self::NotAuthenticated,
            AppError::ResourceNotFound(m) => Self::ResourceNotFound(m.clone()),
            AppError::RateLimited(m) => Self::RateLimited(m.clone()),
            AppError::HttpStatus { status, body } => Self::HttpStatus {
                status: *status,
                body: body.clone(),
            },
            other => Self::Message(other.to_string()),
        }
    }

    fn to_app_error(&self) -> AppError {
        match self {
            Self::NotAuthenticated => AppError::NotAuthenticated,
            Self::ResourceNotFound(m) => AppError::ResourceNotFound(m.clone()),
            Self::RateLimited(m) => AppError::RateLimited(m.clone()),
            Self::HttpStatus { status, body } => AppError::HttpStatus {
                status: *status,
                body: body.clone(),
            },
            Self::Message(m) => AppError::Other(anyhow::anyhow!("{m}")),
        }
    }
}

type InflightSender = tokio::sync::watch::Sender<Option<Result<(u16, String), CoalescedError>>>;
type InflightReceiver = tokio::sync::watch::Receiver<Option<Result<(u16, String), CoalescedError>>>;

#[derive(Default)]
struct ResponseCache {
    ttl: RwLock<Option<Duration>>,
    entries: tokio::sync::RwLock<HashMap<String, CachedRawGet>>,
    inflight: tokio::sync::Mutex<HashMap<String, InflightReceiver>>,
}

impl ResponseCache {
    fn set_ttl(&self, ttl: Option<Duration>) {
        if let Ok(mut guard) = self.ttl.write() {
            *guard = ttl;
        }
    }

    fn ttl(&self) -> Option<Duration> {
        self.ttl.read().ok().and_then(|g| *g)
    }

    async fn get_fresh(&self, key: &str) -> Option<Result<(u16, String), CoalescedError>> {
        let ttl = self.ttl()?;
        let guard = self.entries.read().await;
        let entry = guard.get(key)?;
        if entry.inserted_at.elapsed() < ttl {
            Some(entry.outcome.clone())
        } else {
            None
        }
    }

    async fn put_outcome(&self, key: String, outcome: Result<(u16, String), CoalescedError>) {
        if self.ttl().is_none() {
            return;
        }
        let cacheable = match &outcome {
            Ok((st, _)) => (200..300).contains(st),
            Err(CoalescedError::ResourceNotFound(_)) | Err(CoalescedError::RateLimited(_)) => true,
            Err(CoalescedError::HttpStatus { status, .. }) => matches!(status, 400 | 404 | 429),
            Err(_) => false,
        };
        if !cacheable {
            return;
        }
        let mut guard = self.entries.write().await;
        guard.insert(
            key,
            CachedRawGet {
                outcome,
                inserted_at: Instant::now(),
            },
        );
    }

    async fn remove(&self, key: &str) {
        let mut guard = self.entries.write().await;
        guard.remove(key);
    }

    async fn clear(&self) {
        let mut guard = self.entries.write().await;
        guard.clear();
    }

    async fn len(&self) -> usize {
        let Some(ttl) = self.ttl() else {
            return 0;
        };
        let guard = self.entries.read().await;
        guard
            .values()
            .filter(|e| e.inserted_at.elapsed() < ttl)
            .count()
    }
}

struct InflightCleanup {
    cache: Arc<ResponseCache>,
    key: String,
    active: bool,
}

impl Drop for InflightCleanup {
    fn drop(&mut self) {
        if self.active
            && let Ok(mut guard) = self.cache.inflight.try_lock()
        {
            guard.remove(&self.key);
        }
    }
}

/// Quota-conscious Site24x7 API v2.0 client supporting both Live OAuth calls and offline Mock fixtures.
#[derive(Clone)]
pub struct Site24x7Client {
    mode: BackendMode,
    memory_cache: Arc<RwLock<Option<MemoryMonitorsCache>>>,
    response_cache: Arc<ResponseCache>,
    disk_cache_path: Option<PathBuf>,
    disk_cache_dir: Option<PathBuf>,
    bypass_disk_cache: bool,
    daemon_proxy_enabled: bool,
    retry_base_delay: Duration,
}

/// Builds a shared `reqwest::Client` using `rustls` + embedded `webpki-roots` (skipping OS
/// Keychain root-cert scans on startup), HTTP/2 ALPN + adaptive window, `gzip`/`brotli`, and `tcp_nodelay`.
pub fn build_http_client() -> Result<reqwest::Client, AppError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    // rustls 0.23.48+ deprecates `ring::default_provider` for lacking post-quantum key exchange;
    // W-A3 evaluates `ring` to drop `aws-lc-sys` from the binary.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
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
        .http2_adaptive_window(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .pool_max_idle_per_host(8)
        .build()?)
}

pub(crate) fn default_cache_dir() -> Option<PathBuf> {
    if let Some(base) = BaseDirs::new() {
        return Some(base.home_dir().join(".cache").join("s247"));
    }
    ProjectDirs::from("com", "s247", "s247").map(|dirs| dirs.cache_dir().to_path_buf())
}

pub(crate) fn cache_scope_slug_for_base(base_url: &str) -> String {
    base_url
        .trim_end_matches('/')
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

pub(crate) fn read_fleet_disk_cache_at<T: DeserializeOwned>(
    dir: &Path,
    slug: &str,
    key: &str,
    ttl_secs: u64,
) -> Option<(T, DateTime<Utc>)> {
    let path = dir.join(format!("{key}_{slug}.json"));
    let raw = fs::read(path).ok()?;
    let parsed: DiskFleetCache<T> = serde_json::from_slice(&raw).ok()?;
    let now = unix_now_secs();
    if now.saturating_sub(parsed.cached_at_unix_secs) < ttl_secs {
        Some((parsed.payload, parsed.fetched_at))
    } else {
        None
    }
}

pub(crate) fn read_monitors_disk_cache_at(cache_path: &Path) -> Option<Vec<RawMonitorConfig>> {
    read_disk_cache(cache_path, unix_now_secs())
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
            response_cache: Arc::new(ResponseCache::default()),
            disk_cache_path,
            disk_cache_dir,
            bypass_disk_cache: false,
            daemon_proxy_enabled: true,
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
            response_cache: Arc::new(ResponseCache::default()),
            disk_cache_path,
            disk_cache_dir,
            bypass_disk_cache: false,
            daemon_proxy_enabled: false,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_MS),
        })
    }

    /// Creates an offline Mock client backed by embedded Site24x7 v2.0 JSON fixtures.
    pub fn mock() -> Self {
        Self {
            mode: BackendMode::Mock,
            memory_cache: Arc::new(RwLock::new(None)),
            response_cache: Arc::new(ResponseCache::default()),
            disk_cache_path: None,
            disk_cache_dir: None,
            bypass_disk_cache: false,
            daemon_proxy_enabled: false,
            retry_base_delay: Duration::from_millis(DEFAULT_RETRY_BASE_MS),
        }
    }

    /// Bypasses disk cache reads (`--refresh`) while still refreshing cached values on write.
    pub fn with_bypass_disk_cache(mut self, bypass: bool) -> Self {
        self.bypass_disk_cache = bypass;
        self
    }

    /// Enables a generic in-memory TTL response cache + singleflight on `GET` endpoints (used by MCP & daemon).
    pub fn with_response_cache_ttl(self, ttl: Option<Duration>) -> Self {
        self.response_cache.set_ttl(ttl);
        self
    }

    /// Controls whether CLI live `GET` calls attempt proxying through `$TMPDIR/s247-$UID.sock`.
    pub fn with_daemon_proxy(mut self, enabled: bool) -> Self {
        self.daemon_proxy_enabled = enabled;
        self
    }

    /// Returns the number of currently fresh entries in the in-memory `GET` response cache.
    pub async fn response_cache_len(&self) -> usize {
        self.response_cache.len().await
    }

    /// Clears the in-memory `GET` response cache (called on `refresh=true` or write mutations).
    pub async fn invalidate_response_cache(&self) {
        self.response_cache.clear().await;
    }

    /// Removes a single normalized path from the in-memory `GET` response cache.
    pub async fn invalidate_response_cache_key(&self, path: &str) {
        self.response_cache.remove(&normalize_api_path(path)).await;
    }

    /// Spawns a non-blocking background warm-up task (Keychain preload + TLS 1.3/HTTP2 handshake)
    /// without issuing any stale data API call.
    pub fn spawn_warmup(&self) {
        let BackendMode::Live {
            auth,
            base_url,
            http,
            ..
        } = &self.mode
        else {
            return;
        };

        let auth = Arc::clone(auth);
        let http = Arc::clone(http);
        let warmup_url = base_url.clone();
        tokio::spawn(async move {
            let auth_fut = tokio::task::spawn_blocking(move || {
                let _ = auth.preload_bundle_blocking();
            });
            let http_fut = async {
                let client = match http.get() {
                    Some(c) => c,
                    None => match build_http_client() {
                        Ok(built) => http.get_or_init(|| built),
                        Err(_) => return,
                    },
                };
                // Establish TCP + TLS 1.3 + HTTP/2 ALPN connection pool entry without consuming API quota.
                let _ = client
                    .head(&warmup_url)
                    .timeout(Duration::from_secs(5))
                    .send()
                    .await;
            };
            let _ = tokio::join!(auth_fut, http_fut);
        });
    }

    /// Executes a `GET` on behalf of the local Unix domain socket daemon using its warm cache + HTTP/2 pool.
    pub async fn execute_proxy_get(
        &self,
        path: &str,
        extra_headers: &[(&str, &str)],
        bypass_cache: bool,
    ) -> Result<(u16, String, bool), AppError> {
        let normalized_path = normalize_api_path(path);
        if !bypass_cache
            && extra_headers.is_empty()
            && let Some(Ok((status, body))) = self.response_cache.get_fresh(&normalized_path).await
        {
            return Ok((status, body, true));
        }
        if bypass_cache {
            self.response_cache.remove(&normalized_path).await;
        }
        let (status, body) = self
            .send_live_request_core(Method::GET, &normalized_path, None, extra_headers, false)
            .await?;
        if (200..300).contains(&status) && extra_headers.is_empty() {
            self.response_cache
                .put_outcome(normalized_path, Ok((status, body.clone())))
                .await;
        }
        Ok((status, body, false))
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
            BackendMode::Live { base_url, .. } => cache_scope_slug_for_base(base_url),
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
        read_fleet_disk_cache_at(dir, &self.cache_scope_slug(), key, ttl_secs)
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
        if method == Method::GET {
            let normalized = normalize_api_path(path);
            if !self.bypass_disk_cache
                && let Some(cached) = self.response_cache.get_fresh(&normalized).await
            {
                return cached.map(|(_, b)| b).map_err(|e| e.to_app_error());
            }
            if self.bypass_disk_cache {
                self.response_cache.remove(&normalized).await;
            }
            let (_, body) = self.send_live_get_singleflight(&normalized).await?;
            return Ok(body);
        }

        self.response_cache.clear().await;
        let (_, resp_body) = self
            .send_live_request_core(method, path, body, &[], true)
            .await?;
        Ok(resp_body)
    }

    async fn send_live_get_singleflight(
        &self,
        normalized_path: &str,
    ) -> Result<(u16, String), AppError> {
        enum LeaderOrFollow {
            Leader(InflightSender, InflightCleanup),
            Follow(InflightReceiver),
        }

        let action = {
            let mut inflight = self.response_cache.inflight.lock().await;
            if !self.bypass_disk_cache
                && let Some(cached) = self.response_cache.get_fresh(normalized_path).await
            {
                return cached.map_err(|e| e.to_app_error());
            }
            if let Some(rx) = inflight.get(normalized_path) {
                LeaderOrFollow::Follow(rx.clone())
            } else {
                let (tx, rx) = tokio::sync::watch::channel(None);
                inflight.insert(normalized_path.to_string(), rx);
                LeaderOrFollow::Leader(
                    tx,
                    InflightCleanup {
                        cache: Arc::clone(&self.response_cache),
                        key: normalized_path.to_string(),
                        active: true,
                    },
                )
            }
        };

        match action {
            LeaderOrFollow::Follow(mut rx) => loop {
                if let Some(res) = rx.borrow().clone() {
                    return res.map_err(|e| e.to_app_error());
                }
                if rx.changed().await.is_err() {
                    return self
                        .send_live_request_core(Method::GET, normalized_path, None, &[], true)
                        .await;
                }
            },
            LeaderOrFollow::Leader(tx, mut cleanup) => {
                let outcome = self
                    .send_live_request_core(Method::GET, normalized_path, None, &[], true)
                    .await;
                let broadcast = outcome
                    .as_ref()
                    .map(|(st, b)| (*st, b.clone()))
                    .map_err(CoalescedError::from_app);
                self.response_cache
                    .put_outcome(normalized_path.to_string(), broadcast.clone())
                    .await;
                {
                    let mut inflight = self.response_cache.inflight.lock().await;
                    inflight.remove(normalized_path);
                    cleanup.active = false;
                }
                let _ = tx.send(Some(broadcast));
                outcome
            }
        }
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

        let normalized_path = normalize_api_path(path);

        if self.daemon_proxy_enabled
            && method == Method::GET
            && let Some(proxy_res) = crate::daemon::try_proxy_get_async(
                base_url,
                &normalized_path,
                extra_headers,
                self.bypass_disk_cache,
            )
            .await
        {
            match proxy_res {
                Ok((status, resp_body)) => {
                    if !fail_on_non_success {
                        return Ok((status, resp_body));
                    }
                    if status == StatusCode::NOT_FOUND.as_u16() {
                        return Err(AppError::ResourceNotFound(format!(
                            "Endpoint or resource not found: {normalized_path}"
                        )));
                    }
                    if !(200..300).contains(&status) {
                        return Err(AppError::HttpStatus {
                            status,
                            body: resp_body,
                        });
                    }
                    return Ok((status, resp_body));
                }
                Err(err) => {
                    tracing::debug!(error = %err, "Daemon proxy error; retrying standalone HTTP");
                }
            }
        }

        // Parallel cold bootstrap: overlap Keychain IPC (blocking thread) with reqwest TLS init & DNS resolution.
        let http = match (http.get(), auth.try_cached_valid_token()) {
            (Some(client), Some(_)) => client,
            _ => {
                let auth_c = Arc::clone(auth);
                let host_port = extract_host_port(base_url);
                let token_fut =
                    tokio::task::spawn_blocking(move || auth_c.preload_bundle_blocking());
                let net_fut = async {
                    if let Some(hp) = host_port {
                        let _ = tokio::net::lookup_host(hp).await;
                    }
                };
                let client_res = if http.get().is_some() {
                    let (_, _) = tokio::join!(token_fut, net_fut);
                    Ok(http.get().expect("checked some"))
                } else {
                    let (tok_join, _, built) =
                        tokio::join!(token_fut, net_fut, async { build_http_client() });
                    if let Ok(Err(err)) = tok_join {
                        tracing::debug!(error = %err, "Blocking token preload failed; continuing");
                    }
                    let c = built?;
                    Ok::<&reqwest::Client, AppError>(http.get_or_init(|| c))
                };
                client_res?
            }
        };

        let mut token: ValidToken = auth.ensure_valid_token(*interactive).await?;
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
        self.get_monitors_metadata_shared()
            .await
            .map(Arc::unwrap_or_clone)
    }

    /// Same as [`Self::get_monitors_metadata_cached`], but hands out the cached list itself
    /// instead of a deep copy, so read-only callers never duplicate the fleet metadata.
    pub async fn get_monitors_metadata_shared(
        &self,
    ) -> Result<Arc<Vec<RawMonitorConfig>>, AppError> {
        let now = unix_now_secs();

        if let Ok(guard) = self.memory_cache.read()
            && let Some(cached) = guard.as_ref()
            && now.saturating_sub(cached.cached_at_unix_secs) < MONITORS_CACHE_TTL_SECS
        {
            tracing::debug!(
                count = cached.monitors.len(),
                "Using in-memory monitors metadata cache"
            );
            return Ok(Arc::clone(&cached.monitors));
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
            let disk_cached = Arc::new(disk_cached);
            if let Ok(mut guard) = self.memory_cache.write() {
                *guard = Some(MemoryMonitorsCache {
                    cached_at_unix_secs: now,
                    monitors: Arc::clone(&disk_cached),
                });
            }
            return Ok(disk_cached);
        }

        let monitors: Arc<Vec<RawMonitorConfig>> = Arc::new(self.get("/monitors").await?);

        if let Ok(mut guard) = self.memory_cache.write() {
            *guard = Some(MemoryMonitorsCache {
                cached_at_unix_secs: now,
                monitors: Arc::clone(&monitors),
            });
        }

        if let Some(ref cache_path) = self.disk_cache_path {
            let payload = DiskMonitorsCacheRef {
                cached_at_unix_secs: now,
                monitors: &monitors,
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

#[derive(Deserialize)]
struct RawApiEnvelope<'a> {
    #[serde(default)]
    code: i64,
    #[serde(default)]
    message: String,
    #[serde(borrow, default)]
    data: Option<&'a RawValue>,
}

/// Same field types as [`RawApiEnvelope`], with `data` decoded straight into `T`.
#[derive(Deserialize)]
struct TypedApiEnvelope<T> {
    #[serde(default)]
    code: i64,
    /// Never read: parsed only so a non-string `message` fails here exactly as it does in
    /// [`RawApiEnvelope`].
    #[serde(default)]
    #[allow(dead_code)]
    message: String,
    /// Missing `data` decodes as `None` (serde's rule for `Option` fields).
    data: Option<T>,
}

/// Parses and unwraps the Site24x7 JSON envelope `{"code": 0, "message": "...", "data": ...}`.
pub fn parse_envelope<T: DeserializeOwned>(raw_json: &str) -> Result<T, AppError> {
    // Fast path: one pass over the payload instead of two. It answers only when the two-pass
    // path below would return the same value: `code` is 0 and `data` is present, non-null and
    // parses as `T` from the very same bytes. Anything else (API errors, `null`/missing data,
    // every parse error) falls through, so error text and positions stay exactly as before.
    if let Ok(TypedApiEnvelope {
        code: 0,
        data: Some(data),
        ..
    }) = serde_json::from_str::<TypedApiEnvelope<T>>(raw_json)
    {
        return Ok(data);
    }
    parse_envelope_two_pass(raw_json)
}

/// Reference path: validate the envelope with `data` kept raw, then parse `data` on its own.
/// Defines every result `parse_envelope` must reproduce.
fn parse_envelope_two_pass<T: DeserializeOwned>(raw_json: &str) -> Result<T, AppError> {
    let envelope: RawApiEnvelope<'_> = serde_json::from_str(raw_json)?;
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

    let raw_data = envelope.data.map(RawValue::get).unwrap_or("null");
    Ok(serde_json::from_str(raw_data)?)
}

fn normalize_api_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

fn extract_host_port(base_url: &str) -> Option<(String, u16)> {
    let parsed = url::Url::parse(base_url).ok()?;
    let host = parsed.host_str()?.to_string();
    let port = parsed.port_or_known_default().unwrap_or(443);
    Some((host, port))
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

fn read_disk_cache(path: &Path, now_secs: u64) -> Option<Vec<RawMonitorConfig>> {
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

#[cfg(test)]
mod envelope_tests {
    use super::{AppError, parse_envelope, parse_envelope_two_pass};
    use crate::api::models::{RawCurrentStatusData, RawMonitorConfig};
    use serde::de::DeserializeOwned;
    use std::fmt::Debug;

    fn show<T: Debug>(r: Result<T, AppError>) -> String {
        match r {
            Ok(v) => format!("ok {v:?}"),
            Err(e) => format!("err {e} | {e:?}"),
        }
    }

    fn same<T: DeserializeOwned + Debug>(raw: &str) {
        assert_eq!(
            show(parse_envelope::<T>(raw)),
            show(parse_envelope_two_pass::<T>(raw)),
            "input: {raw}"
        );
    }

    fn all_types(raw: &str) {
        same::<serde_json::Value>(raw);
        same::<Vec<i64>>(raw);
        same::<Option<Vec<i64>>>(raw);
        same::<Vec<RawMonitorConfig>>(raw);
        same::<RawCurrentStatusData>(raw);
        same::<String>(raw);
    }

    #[test]
    fn fast_envelope_matches_two_pass_on_edge_cases() {
        let deep = format!("{}1{}", "[".repeat(127), "]".repeat(127));
        let deeper = format!("{}1{}", "[".repeat(128), "]".repeat(128));
        let cases: Vec<String> = vec![
            r#"{"code":0,"message":"success","data":[1,2]}"#.into(),
            r#"{"data":[1],"code":0}"#.into(),
            r#"{"code":0,"message":"success"}"#.into(),
            r#"{"code":0,"data":null}"#.into(),
            r#"{"code":7,"message":"nope","data":[1]}"#.into(),
            r#"{"code":7,"message":"Rate limit hit","data":{"x":1}}"#.into(),
            r#"{"code":9,"message":"quota","data":"bad"}"#.into(),
            r#"{"code":"0","data":[1]}"#.into(),
            r#"{"code":0,"message":null,"data":[1]}"#.into(),
            r#"{"code":0,"message":5,"data":[1]}"#.into(),
            r#"{"code":0,"data":[1],"data":[2]}"#.into(),
            r#"{"code":0,"code":0,"data":[1]}"#.into(),
            r#"{"code":0,"data":[1]} x"#.into(),
            "  {\"code\":0,\"data\":[1]}\n ".into(),
            r#"[0,"m",[1]]"#.into(),
            r#"[0]"#.into(),
            r#"[0,"m",[1],5]"#.into(),
            r#"{"code":0,"data":{"a":1}}"#.into(),
            r#"{"code":0,"data":"text"}"#.into(),
            r#"{"code":0,"data":[3]}"#.into(),
            r#"{"code":0,"extra":{"deep":[1,{"x":null}]},"data":[4]}"#.into(),
            r#"{"code":0,"data":{"monitors":[{"monitor_id":"1","name":"a","status":1}]}}"#.into(),
            r#"{"code":0,"data":[{"monitor_id":"1","display_name":"a","type":"URL"}]}"#.into(),
            r#"{"code":0,"data":[{"monitor_id":1}]}"#.into(),
            r#"{"code":0,"data":[1,2"#.into(),
            r#"{"code":1.0,"data":[1]}"#.into(),
            r#"{"code":-0,"data":[1]}"#.into(),
            r#"{"code":0,"data":[1]}{"#.into(),
            String::new(),
            "null".into(),
            "[]".into(),
            "{}".into(),
            format!(r#"{{"code":0,"data":{deep}}}"#),
            format!(r#"{{"code":0,"data":{deeper}}}"#),
            format!(r#"{{"code":3,"data":{deeper}}}"#),
        ];
        for raw in &cases {
            all_types(raw);
        }
    }

    #[test]
    fn fast_envelope_matches_two_pass_on_random_envelopes() {
        let mut seed: u64 = 0x5eed_1234_abcd_0001;
        let mut next = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        let codes = ["0", "1", "\"0\"", "-3", "0.5", "null", "1121"];
        let messages = ["\"success\"", "\"rate limit\"", "null", "7", "\"Quota\""];
        let datas = [
            "[1,2,3]",
            "null",
            "{\"a\":[1]}",
            "\"s\"",
            "[]",
            "{}",
            "[1,\"x\"]",
            "{\"monitors\":[]}",
            "[{\"monitor_id\":\"9\"}]",
            "[{\"monitor_id\":9}]",
            "true",
        ];
        for _ in 0..4000 {
            let mut fields: Vec<String> = Vec::new();
            if next(5) > 0 {
                fields.push(format!("\"code\":{}", codes[next(codes.len())]));
            }
            if next(3) > 0 {
                fields.push(format!("\"message\":{}", messages[next(messages.len())]));
            }
            for _ in 0..next(3) {
                fields.push(format!("\"data\":{}", datas[next(datas.len())]));
            }
            if next(4) == 0 {
                fields.push("\"other\":[{\"k\":1}]".into());
            }
            for i in (1..fields.len()).rev() {
                let j = next(i + 1);
                fields.swap(i, j);
            }
            let raw = if next(10) == 0 {
                let vals: Vec<String> = fields
                    .iter()
                    .map(|f| f.split_once(':').map(|(_, v)| v.to_string()).unwrap())
                    .collect();
                format!("[{}]", vals.join(","))
            } else {
                format!("{{{}}}", fields.join(","))
            };
            all_types(&raw);
        }
    }
}
