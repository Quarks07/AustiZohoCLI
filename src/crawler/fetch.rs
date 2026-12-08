//! Controlled HTTP transport, page fetcher (redirects, retries, conditional requests), and robots.txt fetching.

use std::collections::HashSet;
use std::error::Error as StdError;
use std::hash::BuildHasher;
use std::io::{self, Read};
use std::thread;
use std::time::Duration;

use url::Url;

use crate::crawler::error::CrawlError;
use crate::crawler::robots::RobotsFetchOutcome;
use crate::crawler::url::ScopePolicy;

/// Default maximum response body size accepted by [`HttpTransport`] (5 MiB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// Maximum number of redirect hops followed per request.
pub const MAX_REDIRECT_HOPS: usize = 5;

/// Default maximum retry attempts on transient HTTP or transport errors.
pub const DEFAULT_MAX_RETRIES: u32 = 3;

/// Default base exponential backoff in milliseconds.
pub const DEFAULT_BACKOFF_BASE_MS: u64 = 500;

/// Maximum `Retry-After` sleep duration in seconds.
pub const MAX_RETRY_AFTER_SECS: u64 = 60;

/// Raw HTTP response returned by a [`Transport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawResponse {
    pub status: u16,
    /// Response headers with header names lowercased.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RawResponse {
    /// Returns the first header value matching `name` (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Returns all header values matching `name` joined by `", "`, or `None` if empty/absent.
    pub fn header_joined(&self, name: &str) -> Option<String> {
        let joined: Vec<&str> = self
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
            .collect();
        if joined.is_empty() {
            None
        } else {
            Some(joined.join(", "))
        }
    }
}

/// Low-level transport failure before a complete HTTP response is received.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("request timed out")]
    Timeout,
    #[error("network error: {0}")]
    Network(String),
    #[error("response body exceeded {limit} byte limit")]
    BodyTooLarge { limit: usize },
}

/// Pluggable HTTP GET transport so fetcher and crawl engine tests run completely offline.
pub trait Transport {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<RawResponse, TransportError>;
}

/// Blocking `reqwest` + `rustls` HTTP transport with no proxy, no automatic redirects, and bounded streaming.
#[derive(Debug, Clone)]
pub struct HttpTransport {
    client: reqwest::blocking::Client,
    max_body_bytes: usize,
    #[cfg(test)]
    origin_override_port: Option<u16>,
}

impl HttpTransport {
    /// Builds a blocking HTTPS/HTTP transport with no proxies and no automatic redirects.
    pub fn new(
        user_agent: &str,
        connect_timeout: Duration,
        total_timeout: Duration,
        max_body_bytes: usize,
    ) -> Result<Self, CrawlError> {
        let client = build_reqwest_client(user_agent, connect_timeout, total_timeout)?;
        Ok(Self {
            client,
            max_body_bytes,
            #[cfg(test)]
            origin_override_port: None,
        })
    }

    /// Test-only constructor rewriting `https://www.site24x7.com/...` to `http://127.0.0.1:<port>/...`.
    #[cfg(test)]
    pub(crate) fn with_origin_override(
        user_agent: &str,
        connect_timeout: Duration,
        total_timeout: Duration,
        max_body_bytes: usize,
        port: u16,
    ) -> Result<Self, CrawlError> {
        let client = build_reqwest_client(user_agent, connect_timeout, total_timeout)?;
        Ok(Self {
            client,
            max_body_bytes,
            origin_override_port: Some(port),
        })
    }

    #[cfg(test)]
    fn effective_url(&self, url: &Url) -> Url {
        if let Some(port) = self.origin_override_port
            && url.scheme() == "https"
            && url.host_str() == Some("www.site24x7.com")
            && url.port().is_none()
        {
            let mut rewritten = url.clone();
            let _ = rewritten.set_scheme("http");
            let _ = rewritten.set_host(Some("127.0.0.1"));
            let _ = rewritten.set_port(Some(port));
            return rewritten;
        }
        url.clone()
    }

    #[cfg(not(test))]
    fn effective_url(&self, url: &Url) -> Url {
        url.clone()
    }
}

fn build_reqwest_client(
    user_agent: &str,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<reqwest::blocking::Client, CrawlError> {
    reqwest::blocking::Client::builder()
        .user_agent(user_agent)
        .connect_timeout(connect_timeout)
        .timeout(total_timeout)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|err| CrawlError::Client(err.to_string()))
}

impl Transport for HttpTransport {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<RawResponse, TransportError> {
        let target_url = self.effective_url(url);
        let mut req = self.client.get(target_url);
        for (name, value) in headers {
            req = req.header(*name, value);
        }

        let resp = req.send().map_err(|err| classify_reqwest_error(&err))?;
        let status = resp.status().as_u16();
        let resp_headers = resp
            .headers()
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect();

        let max_u64 = u64::try_from(self.max_body_bytes).unwrap_or(u64::MAX);
        if resp.content_length().is_some_and(|len| len > max_u64) {
            return Err(TransportError::BodyTooLarge {
                limit: self.max_body_bytes,
            });
        }

        let mut body = Vec::new();
        let mut limited = resp.take(max_u64.saturating_add(1));
        if let Err(err) = limited.read_to_end(&mut body) {
            return Err(classify_read_error(&err));
        }
        if body.len() > self.max_body_bytes {
            return Err(TransportError::BodyTooLarge {
                limit: self.max_body_bytes,
            });
        }

        Ok(RawResponse {
            status,
            headers: resp_headers,
            body,
        })
    }
}

fn classify_reqwest_error(err: &reqwest::Error) -> TransportError {
    if err.is_timeout() || has_timeout_in_chain(err) {
        TransportError::Timeout
    } else {
        TransportError::Network(err.to_string())
    }
}

fn classify_read_error(err: &io::Error) -> TransportError {
    if err.kind() == io::ErrorKind::TimedOut || has_timeout_in_chain(err) {
        TransportError::Timeout
    } else {
        TransportError::Network(err.to_string())
    }
}

fn has_timeout_in_chain(err: &(dyn StdError + 'static)) -> bool {
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(node) = current {
        if let Some(io_err) = node.downcast_ref::<io::Error>()
            && io_err.kind() == io::ErrorKind::TimedOut
        {
            return true;
        }
        if let Some(req_err) = node.downcast_ref::<reqwest::Error>()
            && req_err.is_timeout()
        {
            return true;
        }
        current = node.source();
    }
    false
}

/// Stored HTTP conditional validators sent on re-crawl when not forced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// Controls conditional headers and retry behavior in [`fetch_page`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchOptions {
    pub force: bool,
    pub max_retries: u32,
    pub backoff_base_ms: u64,
}

impl Default for FetchOptions {
    fn default() -> Self {
        Self {
            force: false,
            max_retries: DEFAULT_MAX_RETRIES,
            backoff_base_ms: DEFAULT_BACKOFF_BASE_MS,
        }
    }
}

/// Typed result of fetching one documentation page with manual redirects and retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    Page {
        final_url: Url,
        status: u16,
        body: String,
        etag: Option<String>,
        last_modified: Option<String>,
        x_robots_tag: Option<String>,
    },
    NotModified {
        final_url: Url,
    },
    Gone {
        status: u16,
    },
    RedirectRejected {
        to: String,
        reason: String,
    },
    NotHtml {
        content_type: String,
    },
    Failed {
        reason: String,
    },
}

/// Fetches `url` with conditional validators, manual scope-checked redirects, and bounded retries.
pub fn fetch_page(
    transport: &dyn Transport,
    scope: &ScopePolicy,
    url: &Url,
    validators: &Validators,
    opts: &FetchOptions,
) -> FetchOutcome {
    fetch_page_with_sleeper(transport, scope, url, validators, opts, &mut |d| {
        thread::sleep(d);
    })
}

pub(crate) fn fetch_page_with_sleeper(
    transport: &dyn Transport,
    scope: &ScopePolicy,
    url: &Url,
    validators: &Validators,
    opts: &FetchOptions,
    sleep: &mut dyn FnMut(Duration),
) -> FetchOutcome {
    let mut current = url.clone();
    let mut seen = HashSet::from([current.as_str().to_string()]);
    let mut hops = 0usize;

    loop {
        let mut req_headers: Vec<(&str, String)> = Vec::new();
        if hops == 0 && !opts.force {
            if let Some(etag) = validators
                .etag
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                req_headers.push(("If-None-Match", etag.to_string()));
            }
            if let Some(lm) = validators
                .last_modified
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                req_headers.push(("If-Modified-Since", lm.to_string()));
            }
        }

        let mut attempt = 0u32;
        let resp = loop {
            match transport.get(&current, &req_headers) {
                Ok(r) => {
                    if is_retryable_status(r.status) {
                        if attempt < opts.max_retries {
                            let delay =
                                retry_delay(opts.backoff_base_ms, attempt, r.header("retry-after"));
                            if !delay.is_zero() {
                                sleep(delay);
                            }
                            attempt += 1;
                            continue;
                        }
                        return FetchOutcome::Failed {
                            reason: format_retry_exhausted(
                                &format!("HTTP {}", r.status),
                                opts.max_retries,
                            ),
                        };
                    }
                    break r;
                }
                Err(TransportError::BodyTooLarge { limit }) => {
                    return FetchOutcome::Failed {
                        reason: format!("response body exceeded {limit} byte limit"),
                    };
                }
                Err(err @ (TransportError::Timeout | TransportError::Network(_))) => {
                    if attempt < opts.max_retries {
                        let delay = retry_delay(opts.backoff_base_ms, attempt, None);
                        if !delay.is_zero() {
                            sleep(delay);
                        }
                        attempt += 1;
                        continue;
                    }
                    return FetchOutcome::Failed {
                        reason: format_retry_exhausted(&err.to_string(), opts.max_retries),
                    };
                }
            }
        };

        match resp.status {
            304 => return FetchOutcome::NotModified { final_url: current },
            404 | 410 => {
                return FetchOutcome::Gone {
                    status: resp.status,
                };
            }
            s if is_redirect_status(s) => {
                hops += 1;
                if hops > MAX_REDIRECT_HOPS {
                    return FetchOutcome::Failed {
                        reason: format!("too many redirects (limit {MAX_REDIRECT_HOPS})"),
                    };
                }
                let Some(loc) = resp.header("location").map(str::trim) else {
                    return FetchOutcome::Failed {
                        reason: format!("HTTP {s} redirect missing Location header"),
                    };
                };
                let next = match scope.normalize(Some(&current), loc) {
                    Ok(u) => u,
                    Err(reason) => {
                        return FetchOutcome::RedirectRejected {
                            to: loc.to_string(),
                            reason: reason.to_string(),
                        };
                    }
                };
                if !seen.insert(next.as_str().to_string()) {
                    return FetchOutcome::Failed {
                        reason: format!("redirect loop detected at {next}"),
                    };
                }
                current = next;
            }
            200..=299 => {
                let raw_ct = resp.header("content-type").map(str::trim).unwrap_or("");
                if !is_html_content_type(raw_ct) {
                    return FetchOutcome::NotHtml {
                        content_type: raw_ct.to_string(),
                    };
                }
                let body = String::from_utf8_lossy(&resp.body).into_owned();
                let etag = resp
                    .header("etag")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let last_modified = resp
                    .header("last-modified")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let x_robots_tag = resp.header_joined("x-robots-tag");
                return FetchOutcome::Page {
                    final_url: current,
                    status: resp.status,
                    body,
                    etag,
                    last_modified,
                    x_robots_tag,
                };
            }
            s => {
                return FetchOutcome::Failed {
                    reason: format!("HTTP {s}"),
                };
            }
        }
    }
}

/// Fetches `https://<scope.host()>/robots.txt`, following up to 5 same-origin redirects.
pub fn fetch_robots(transport: &dyn Transport, scope: &ScopePolicy) -> RobotsFetchOutcome {
    let Ok(start_url) = Url::parse(&format!("https://{}/robots.txt", scope.host())) else {
        return RobotsFetchOutcome::Network;
    };
    let mut current = start_url;
    let mut seen = HashSet::from([current.as_str().to_string()]);

    for hop in 0..=MAX_REDIRECT_HOPS {
        let resp = match transport.get(&current, &[]) {
            Ok(r) => r,
            Err(TransportError::Timeout) => return RobotsFetchOutcome::Timeout,
            Err(TransportError::Network(_) | TransportError::BodyTooLarge { .. }) => {
                return RobotsFetchOutcome::Network;
            }
        };

        match resp.status {
            200 => {
                return RobotsFetchOutcome::Fetched {
                    body: String::from_utf8_lossy(&resp.body).into_owned(),
                };
            }
            404 | 410 => return RobotsFetchOutcome::NotFound,
            s if is_redirect_status(s) => {
                if hop == MAX_REDIRECT_HOPS {
                    return RobotsFetchOutcome::Network;
                }
                let Some(loc) = resp
                    .header("location")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                else {
                    return RobotsFetchOutcome::Network;
                };
                let Ok(mut next) = current.join(loc) else {
                    return RobotsFetchOutcome::Network;
                };
                next.set_fragment(None);
                if next.scheme() != "https"
                    || next.host_str() != Some(scope.host())
                    || next.port().is_some()
                    || !next.username().is_empty()
                    || next.password().is_some()
                {
                    return RobotsFetchOutcome::CrossOriginRedirect;
                }
                if !seen.insert(next.as_str().to_string()) {
                    return RobotsFetchOutcome::Network;
                }
                current = next;
            }
            s if (400..500).contains(&s) => return RobotsFetchOutcome::OtherClientError(s),
            s if (500..600).contains(&s) => return RobotsFetchOutcome::ServerError(s),
            s => return RobotsFetchOutcome::OtherClientError(s),
        }
    }

    RobotsFetchOutcome::Network
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn is_retryable_status(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504)
}

fn is_html_content_type(raw: &str) -> bool {
    let media_type = raw.split(';').next().unwrap_or("").trim();
    media_type.eq_ignore_ascii_case("text/html")
        || media_type.eq_ignore_ascii_case("application/xhtml+xml")
}

fn format_retry_exhausted(detail: &str, max_retries: u32) -> String {
    if max_retries == 0 {
        detail.to_string()
    } else {
        format!("{detail} after {max_retries} retries")
    }
}

fn retry_delay(backoff_base_ms: u64, attempt: u32, retry_after_header: Option<&str>) -> Duration {
    if let Some(secs) = retry_after_header.and_then(parse_retry_after_secs) {
        return Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS));
    }
    if backoff_base_ms == 0 {
        return Duration::ZERO;
    }
    let factor = 1u64.checked_shl(attempt.min(30)).unwrap_or(u64::MAX);
    let base = backoff_base_ms.saturating_mul(factor);
    let jitter = compute_jitter_ms(base);
    Duration::from_millis(base.saturating_add(jitter))
}

fn parse_retry_after_secs(raw: &str) -> Option<u64> {
    raw.trim().parse::<u64>().ok()
}

fn compute_jitter_ms(base_ms: u64) -> u64 {
    if base_ms == 0 {
        return 0;
    }
    let hash = std::collections::hash_map::RandomState::new().hash_one(base_ms);
    let bps = hash % 2501;
    base_ms.saturating_mul(bps) / 10_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::Instant;

    struct LoopbackHttp {
        port: u16,
        stop: Arc<AtomicBool>,
        server: Arc<tiny_http::Server>,
        handle: Option<JoinHandle<()>>,
    }

    impl LoopbackHttp {
        fn start<F>(handler: F) -> Self
        where
            F: Fn(tiny_http::Request) + Send + 'static,
        {
            let server =
                Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("bind 127.0.0.1:0"));
            let port = server.server_addr().to_ip().expect("socket addr").port();
            let stop = Arc::new(AtomicBool::new(false));

            let server_bg = Arc::clone(&server);
            let stop_bg = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match server_bg.recv_timeout(Duration::from_millis(25)) {
                        Ok(Some(req)) => handler(req),
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            });

            Self {
                port,
                stop,
                server,
                handle: Some(handle),
            }
        }
    }

    impl Drop for LoopbackHttp {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.server.unblock();
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn site24x7_scope() -> ScopePolicy {
        ScopePolicy::new("www.site24x7.com", "/help/").expect("scope")
    }

    fn test_transport(port: u16, max_body_bytes: usize, total_timeout: Duration) -> HttpTransport {
        HttpTransport::with_origin_override(
            "s247-test/0.1",
            Duration::from_secs(2),
            total_timeout,
            max_body_bytes,
            port,
        )
        .expect("build test transport")
    }

    fn fast_opts(force: bool) -> FetchOptions {
        FetchOptions {
            force,
            max_retries: 3,
            backoff_base_ms: 0,
        }
    }

    fn header(name: &str, value: &str) -> tiny_http::Header {
        tiny_http::Header::from_bytes(name, value).expect("header")
    }

    #[test]
    fn page_outcome_user_agent_and_conditional_headers_vs_force() {
        type RecordedHeaders = Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>;
        let seen_headers: RecordedHeaders = Arc::new(Mutex::new(Vec::new()));
        let seen_bg = Arc::clone(&seen_headers);

        let srv = LoopbackHttp::start(move |req| {
            let hdrs = req
                .headers()
                .iter()
                .map(|h| {
                    (
                        h.field.as_str().as_str().to_ascii_lowercase(),
                        h.value.as_str().to_string(),
                    )
                })
                .collect::<Vec<_>>();
            seen_bg
                .lock()
                .expect("lock")
                .push((req.url().to_string(), hdrs));

            if req.url() == "/help/cond.html" {
                let has_inm = req
                    .headers()
                    .iter()
                    .any(|h| h.field.equiv("If-None-Match") && h.value.as_str() == "\"e1\"");
                if has_inm {
                    let _ = req.respond(tiny_http::Response::empty(304));
                    return;
                }
            }

            let resp = tiny_http::Response::from_string(
                "<html><body><article><h1>Hi</h1></article></body></html>",
            )
            .with_status_code(200)
            .with_header(header("Content-Type", "Text/HTML; charset=utf-8"))
            .with_header(header("ETag", "\"e2\""))
            .with_header(header("Last-Modified", "Tue, 08 Dec 2026 00:00:00 GMT"))
            .with_header(header("X-Robots-Tag", "nofollow"));
            let _ = req.respond(resp);
        });

        let transport = test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5));
        let scope = site24x7_scope();
        let url = Url::parse("https://www.site24x7.com/help/cond.html").expect("url");
        let validators = Validators {
            etag: Some("\"e1\"".to_string()),
            last_modified: Some("Mon, 07 Dec 2026 00:00:00 GMT".to_string()),
        };

        // Normal conditional request -> 304 NotModified
        let out1 = fetch_page(&transport, &scope, &url, &validators, &fast_opts(false));
        assert_eq!(
            out1,
            FetchOutcome::NotModified {
                final_url: url.clone()
            }
        );

        // With --force -> drops conditional headers -> 200 Page
        let out2 = fetch_page(&transport, &scope, &url, &validators, &fast_opts(true));
        match out2 {
            FetchOutcome::Page {
                final_url,
                status,
                body,
                etag,
                last_modified,
                x_robots_tag,
            } => {
                assert_eq!(final_url, url);
                assert_eq!(status, 200);
                assert!(body.contains("<h1>Hi</h1>"));
                assert_eq!(etag.as_deref(), Some("\"e2\""));
                assert_eq!(
                    last_modified.as_deref(),
                    Some("Tue, 08 Dec 2026 00:00:00 GMT")
                );
                assert_eq!(x_robots_tag.as_deref(), Some("nofollow"));
            }
            other => panic!("expected Page, got {other:?}"),
        }

        let captured = seen_headers.lock().expect("lock");
        assert_eq!(captured.len(), 2);
        assert!(
            captured[0]
                .1
                .iter()
                .any(|(k, v)| k == "user-agent" && v == "s247-test/0.1")
        );
        assert!(
            captured[0]
                .1
                .iter()
                .any(|(k, v)| k == "if-none-match" && v == "\"e1\"")
        );
        assert!(
            captured[0]
                .1
                .iter()
                .any(|(k, v)| k == "if-modified-since" && v == "Mon, 07 Dec 2026 00:00:00 GMT")
        );
        assert!(
            !captured[1]
                .1
                .iter()
                .any(|(k, _)| k == "if-none-match" || k == "if-modified-since")
        );
    }

    #[test]
    fn gone_and_not_html_and_other_4xx_outcomes() {
        let srv = LoopbackHttp::start(|req| match req.url() {
            "/help/missing404" => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
            "/help/missing410" => {
                let _ = req.respond(tiny_http::Response::empty(410));
            }
            "/help/forbidden" => {
                let _ = req.respond(tiny_http::Response::empty(403));
            }
            "/help/pdf-doc" => {
                let resp = tiny_http::Response::from_string("%PDF-1.4")
                    .with_status_code(200)
                    .with_header(header("Content-Type", "application/pdf"));
                let _ = req.respond(resp);
            }
            "/help/xhtml" => {
                let resp = tiny_http::Response::from_string("<html/>")
                    .with_status_code(200)
                    .with_header(header(
                        "Content-Type",
                        "APPLICATION/XHTML+XML; charset=utf-8",
                    ));
                let _ = req.respond(resp);
            }
            _ => {
                let _ = req.respond(tiny_http::Response::empty(500));
            }
        });

        let transport = test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5));
        let scope = site24x7_scope();
        let no_val = Validators::default();
        let opts = fast_opts(false);

        assert_eq!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/missing404").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Gone { status: 404 }
        );
        assert_eq!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/missing410").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Gone { status: 410 }
        );
        assert_eq!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/pdf-doc").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::NotHtml {
                content_type: "application/pdf".to_string()
            }
        );
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/xhtml").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Page { status: 200, .. }
        ));
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/forbidden").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Failed { reason } if reason.contains("403")
        ));
    }

    #[test]
    fn manual_redirects_in_scope_rejected_loop_and_hop_cap() {
        let srv = LoopbackHttp::start(|req| match req.url() {
            "/help/r1" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301)
                        .with_header(header("Location", "/help/final.html?utm_source=nav#sec")),
                );
            }
            "/help/final.html" => {
                let _ = req.respond(
                    tiny_http::Response::from_string("ok")
                        .with_status_code(200)
                        .with_header(header("Content-Type", "text/html")),
                );
            }
            "/help/out" => {
                let _ = req.respond(
                    tiny_http::Response::empty(302)
                        .with_header(header("Location", "https://www.site24x7.eu/help/a.html")),
                );
            }
            "/help/loop-a" => {
                let _ = req.respond(
                    tiny_http::Response::empty(302).with_header(header("Location", "/help/loop-b")),
                );
            }
            "/help/loop-b" => {
                let _ = req.respond(
                    tiny_http::Response::empty(302).with_header(header("Location", "/help/loop-a")),
                );
            }
            "/help/hop-0" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-1")),
                );
            }
            "/help/hop-1" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-2")),
                );
            }
            "/help/hop-2" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-3")),
                );
            }
            "/help/hop-3" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-4")),
                );
            }
            "/help/hop-4" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-5")),
                );
            }
            "/help/hop-5" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301).with_header(header("Location", "/help/hop-6")),
                );
            }
            _ => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
        });

        let transport = test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5));
        let scope = site24x7_scope();
        let no_val = Validators::default();
        let opts = fast_opts(false);

        // In-scope redirect normalizes tracking params & fragment
        match fetch_page(
            &transport,
            &scope,
            &Url::parse("https://www.site24x7.com/help/r1").expect("u"),
            &no_val,
            &opts,
        ) {
            FetchOutcome::Page { final_url, .. } => {
                assert_eq!(
                    final_url.as_str(),
                    "https://www.site24x7.com/help/final.html"
                );
            }
            other => panic!("expected Page, got {other:?}"),
        }

        // Out-of-scope redirect -> RedirectRejected
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/out").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::RedirectRejected { to, .. } if to.contains("site24x7.eu")
        ));

        // Loop -> Failed
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/loop-a").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Failed { reason } if reason.contains("loop")
        ));

        // > 5 hops -> Failed
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/hop-0").expect("u"),
                &no_val,
                &opts,
            ),
            FetchOutcome::Failed { reason } if reason.contains("too many redirects")
        ));
    }

    #[test]
    fn retries_503_and_retry_after_and_timeout_and_body_cap() {
        let attempts_503 = Arc::new(AtomicUsize::new(0));
        let attempts_503_bg = Arc::clone(&attempts_503);

        let attempts_ra = Arc::new(AtomicUsize::new(0));
        let attempts_ra_bg = Arc::clone(&attempts_ra);

        let srv = LoopbackHttp::start(move |req| match req.url() {
            "/help/flaky" => {
                let n = attempts_503_bg.fetch_add(1, Ordering::SeqCst);
                if n < 2 {
                    let _ = req.respond(tiny_http::Response::empty(503));
                } else {
                    let _ = req.respond(
                        tiny_http::Response::from_string("recovered")
                            .with_status_code(200)
                            .with_header(header("Content-Type", "text/html")),
                    );
                }
            }
            "/help/always-429" => {
                let _ = req.respond(tiny_http::Response::empty(429));
            }
            "/help/retry-after" => {
                let n = attempts_ra_bg.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    let _ = req.respond(
                        tiny_http::Response::empty(429).with_header(header("Retry-After", "1")),
                    );
                } else {
                    let _ = req.respond(
                        tiny_http::Response::from_string("ok-after-1s")
                            .with_status_code(200)
                            .with_header(header("Content-Type", "text/html")),
                    );
                }
            }
            "/help/slow" => {
                thread::sleep(Duration::from_millis(250));
                let _ = req.respond(
                    tiny_http::Response::from_string("too-late")
                        .with_status_code(200)
                        .with_header(header("Content-Type", "text/html")),
                );
            }
            "/help/big" => {
                let _ = req.respond(
                    tiny_http::Response::from_string("0123456789abcdef")
                        .with_status_code(200)
                        .with_header(header("Content-Type", "text/html")),
                );
            }
            _ => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
        });

        let transport = test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5));
        let scope = site24x7_scope();
        let no_val = Validators::default();

        // 503 retries twice then succeeds
        let out = fetch_page(
            &transport,
            &scope,
            &Url::parse("https://www.site24x7.com/help/flaky").expect("u"),
            &no_val,
            &fast_opts(false),
        );
        assert!(matches!(out, FetchOutcome::Page { body, .. } if body == "recovered"));
        assert_eq!(attempts_503.load(Ordering::SeqCst), 3);

        // Always 429 exhausts retries -> Failed
        assert!(matches!(
            fetch_page(
                &transport,
                &scope,
                &Url::parse("https://www.site24x7.com/help/always-429").expect("u"),
                &no_val,
                &fast_opts(false),
            ),
            FetchOutcome::Failed { reason } if reason.contains("429")
        ));

        // Retry-After: 1 sleeps ~1s (<= 1.5s wall time, Retry-After header <= 1s)
        let started = Instant::now();
        let ra_out = fetch_page(
            &transport,
            &scope,
            &Url::parse("https://www.site24x7.com/help/retry-after").expect("u"),
            &no_val,
            &fast_opts(false),
        );
        let elapsed = started.elapsed();
        assert!(matches!(ra_out, FetchOutcome::Page { body, .. } if body == "ok-after-1s"));
        assert!(elapsed >= Duration::from_millis(900), "elapsed={elapsed:?}");
        assert!(elapsed < Duration::from_secs(2), "elapsed={elapsed:?}");

        // Retry-After cap at 60s & exponential backoff + jitter bounds
        assert_eq!(
            retry_delay(0, 0, Some("120")),
            Duration::from_secs(MAX_RETRY_AFTER_SECS)
        );
        let d0 = retry_delay(100, 0, None);
        assert!((100..=125).contains(&d0.as_millis()));
        let d2 = retry_delay(100, 2, None);
        assert!((400..=500).contains(&d2.as_millis()));

        // Short total_timeout -> Timeout retried -> Failed
        let short_timeout_transport =
            test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_millis(60));
        let slow_out = fetch_page(
            &short_timeout_transport,
            &scope,
            &Url::parse("https://www.site24x7.com/help/slow").expect("u"),
            &no_val,
            &FetchOptions {
                force: false,
                max_retries: 1,
                backoff_base_ms: 0,
            },
        );
        assert!(matches!(
            slow_out,
            FetchOutcome::Failed { reason } if reason.contains("timed out")
        ));

        // Body cap exceeded -> BodyTooLarge -> Failed immediately
        let tiny_cap_transport = test_transport(srv.port, 8, Duration::from_secs(5));
        let big_out = fetch_page(
            &tiny_cap_transport,
            &scope,
            &Url::parse("https://www.site24x7.com/help/big").expect("u"),
            &no_val,
            &fast_opts(false),
        );
        assert!(matches!(
            big_out,
            FetchOutcome::Failed { reason } if reason.contains("exceeded 8 byte limit")
        ));
    }

    #[test]
    fn fetch_robots_maps_status_codes_and_same_origin_redirects() {
        let srv = LoopbackHttp::start(|req| match req.url() {
            "/robots.txt" => {
                let _ = req.respond(
                    tiny_http::Response::empty(301)
                        .with_header(header("Location", "/robots-v2.txt")),
                );
            }
            "/robots-v2.txt" => {
                let _ = req.respond(
                    tiny_http::Response::from_string("User-agent: *\nDisallow: /help/secret/\n")
                        .with_status_code(200),
                );
            }
            _ => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
        });

        let transport = test_transport(srv.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5));
        let scope = site24x7_scope();
        assert_eq!(
            fetch_robots(&transport, &scope),
            RobotsFetchOutcome::Fetched {
                body: "User-agent: *\nDisallow: /help/secret/\n".to_string()
            }
        );

        let srv_404 = LoopbackHttp::start(|req| {
            let _ = req.respond(tiny_http::Response::empty(404));
        });
        assert_eq!(
            fetch_robots(
                &test_transport(srv_404.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5)),
                &scope
            ),
            RobotsFetchOutcome::NotFound
        );

        let srv_403 = LoopbackHttp::start(|req| {
            let _ = req.respond(tiny_http::Response::empty(403));
        });
        assert_eq!(
            fetch_robots(
                &test_transport(srv_403.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5)),
                &scope
            ),
            RobotsFetchOutcome::OtherClientError(403)
        );

        let srv_503 = LoopbackHttp::start(|req| {
            let _ = req.respond(tiny_http::Response::empty(503));
        });
        assert_eq!(
            fetch_robots(
                &test_transport(srv_503.port, DEFAULT_MAX_BODY_BYTES, Duration::from_secs(5)),
                &scope
            ),
            RobotsFetchOutcome::ServerError(503)
        );

        let srv_cross = LoopbackHttp::start(|req| {
            let _ = req.respond(
                tiny_http::Response::empty(302)
                    .with_header(header("Location", "https://other.site24x7.com/robots.txt")),
            );
        });
        assert_eq!(
            fetch_robots(
                &test_transport(
                    srv_cross.port,
                    DEFAULT_MAX_BODY_BYTES,
                    Duration::from_secs(5)
                ),
                &scope
            ),
            RobotsFetchOutcome::CrossOriginRedirect
        );

        let srv_slow = LoopbackHttp::start(|req| {
            thread::sleep(Duration::from_millis(200));
            let _ = req.respond(tiny_http::Response::empty(200));
        });
        assert_eq!(
            fetch_robots(
                &test_transport(
                    srv_slow.port,
                    DEFAULT_MAX_BODY_BYTES,
                    Duration::from_millis(50)
                ),
                &scope
            ),
            RobotsFetchOutcome::Timeout
        );
    }
}
