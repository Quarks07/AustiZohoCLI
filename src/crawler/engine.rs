//! Breadth-first incremental crawl engine with robots.txt fail-closed policy, rate limiting, and SQLite persistence.

use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};
use std::thread;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use url::Url;

use crate::crawler::chunk::{self, Chunk, ChunkingConfig};
use crate::crawler::error::CrawlError;
use crate::crawler::extract::{self, ExtractConfig, ExtractError};
use crate::crawler::fetch::{
    FetchOptions, FetchOutcome, RawResponse, Transport, TransportError, Validators,
    fetch_page_with_sleeper, fetch_robots,
};
use crate::crawler::robots::{self, RobotsFetchOutcome, RobotsPolicy};
use crate::crawler::url::ScopePolicy;
use crate::hashing::sha256_hex;
use crate::storage::StorageError;
use crate::storage::documents::{
    AliasKind, ChunkRecord, DocumentStatus, PageRecord, StatusReason, UpsertOutcome, add_alias,
    document_status_and_validators, find_document_id, find_document_status_and_hash, links_of,
    mark_not_modified, set_status, store_crawled_page,
};
use crate::storage::runs::{RunCounters, RunStatus, finish_run, start_run};

const ROBOTS_USER_AGENT_TOKEN: &str = "s247";
const DEFAULT_HOST: &str = "www.site24x7.com";
const DEFAULT_PATH_PREFIX: &str = "/help/";
const DEFAULT_MAX_PAGES: u32 = 500;
const DEFAULT_MAX_DEPTH: u32 = 6;
const DEFAULT_REQUEST_DELAY_MS: u64 = 1000;

/// Errors returned by [`crawl`] and [`crawl_with_sleeper`].
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Crawl(#[from] CrawlError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Configuration for a single crawl run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlOptions {
    pub seeds: Vec<String>,
    pub allowed_host: String,
    pub allowed_path_prefix: String,
    pub max_pages: u32,
    pub max_depth: u32,
    pub request_delay_ms: u64,
    pub dry_run: bool,
    pub force: bool,
    pub fetch: FetchOptions,
    pub extract: ExtractConfig,
    pub chunking: ChunkingConfig,
}

impl Default for CrawlOptions {
    fn default() -> Self {
        Self {
            seeds: vec!["https://www.site24x7.com/help/".to_string()],
            allowed_host: DEFAULT_HOST.to_string(),
            allowed_path_prefix: DEFAULT_PATH_PREFIX.to_string(),
            max_pages: DEFAULT_MAX_PAGES,
            max_depth: DEFAULT_MAX_DEPTH,
            request_delay_ms: DEFAULT_REQUEST_DELAY_MS,
            dry_run: false,
            force: false,
            fetch: FetchOptions::default(),
            extract: ExtractConfig::default(),
            chunking: ChunkingConfig::default(),
        }
    }
}

/// Outcome recorded for one queued URL during a crawl run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageOutcome {
    New,
    Updated,
    Unchanged,
    NotModified,
    Missing,
    Disallowed,
    Failed,
    Skipped,
}

impl PageOutcome {
    /// Short lowercase label suitable for logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Updated => "updated",
            Self::Unchanged => "unchanged",
            Self::NotModified => "not_modified",
            Self::Missing => "missing",
            Self::Disallowed => "disallowed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
}

/// Progress event emitted after handling each URL in the crawl queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlEvent {
    pub url: String,
    pub depth: u32,
    pub outcome: PageOutcome,
    pub detail: Option<String>,
}

/// Full run counters, including in-memory `skipped` count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CrawlCounters {
    pub visited: u64,
    pub new: u64,
    pub updated: u64,
    pub unchanged: u64,
    pub not_modified: u64,
    pub missing: u64,
    pub disallowed: u64,
    pub failed: u64,
    pub skipped: u64,
}

impl CrawlCounters {
    /// Converts persisted counters into [`RunCounters`].
    pub fn to_run_counters(self) -> RunCounters {
        RunCounters {
            visited: self.visited,
            new: self.new,
            updated: self.updated,
            unchanged: self.unchanged,
            not_modified: self.not_modified,
            missing: self.missing,
            disallowed: self.disallowed,
            failed: self.failed,
        }
    }
}

/// Final summary returned by a completed crawl run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlReport {
    pub run_id: i64,
    pub counters: CrawlCounters,
    pub pages_limit_reached: bool,
    pub elapsed_ms: u64,
    pub seeds: Vec<String>,
}

/// Executes a breadth-first crawl against `conn` and `transport`, sleeping with `std::thread::sleep`.
pub fn crawl(
    conn: &Connection,
    transport: &dyn Transport,
    opts: &CrawlOptions,
    progress: &mut dyn FnMut(&CrawlEvent),
) -> Result<CrawlReport, EngineError> {
    let mut sleeper = |d: Duration| thread::sleep(d);
    crawl_internal(conn, transport, opts, progress, &mut sleeper, false)
}

/// Executes a breadth-first crawl with an injectable sleeper (virtual clock, never sleeps for real).
pub fn crawl_with_sleeper(
    conn: &Connection,
    transport: &dyn Transport,
    opts: &CrawlOptions,
    progress: &mut dyn FnMut(&CrawlEvent),
    sleep: &mut dyn FnMut(Duration),
) -> Result<CrawlReport, EngineError> {
    crawl_internal(conn, transport, opts, progress, sleep, true)
}

fn crawl_internal(
    conn: &Connection,
    transport: &dyn Transport,
    opts: &CrawlOptions,
    progress: &mut dyn FnMut(&CrawlEvent),
    sleep: &mut dyn FnMut(Duration),
    virtual_clock: bool,
) -> Result<CrawlReport, EngineError> {
    let started = Instant::now();

    let scope = ScopePolicy::new(&opts.allowed_host, &opts.allowed_path_prefix)
        .map_err(|err| CrawlError::Scope(err.to_string()))?;
    opts.chunking
        .validate()
        .map_err(|err| CrawlError::Chunking(err.to_string()))?;

    let seed_urls = validate_and_normalize_seeds(&scope, &opts.seeds)?;
    let seeds: Vec<String> = seed_urls.iter().map(|u| u.as_str().to_string()).collect();

    let run_id = start_run(conn, &seeds, opts.dry_run)?;
    let mut counters = CrawlCounters::default();

    let result = run_crawl_body(
        conn,
        transport,
        &scope,
        opts,
        run_id,
        seed_urls,
        &mut counters,
        progress,
        sleep,
        virtual_clock,
    );

    match result {
        Ok(pages_limit_reached) => {
            finish_run(
                conn,
                run_id,
                RunStatus::Completed,
                &counters.to_run_counters(),
                None,
            )?;
            let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            Ok(CrawlReport {
                run_id,
                counters,
                pages_limit_reached,
                elapsed_ms,
                seeds,
            })
        }
        Err(err) => {
            let _ = finish_run(
                conn,
                run_id,
                RunStatus::Failed,
                &counters.to_run_counters(),
                Some(&err.to_string()),
            );
            Err(err)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_crawl_body(
    conn: &Connection,
    transport: &dyn Transport,
    scope: &ScopePolicy,
    opts: &CrawlOptions,
    run_id: i64,
    seed_urls: Vec<Url>,
    counters: &mut CrawlCounters,
    progress: &mut dyn FnMut(&CrawlEvent),
    sleep: &mut dyn FnMut(Duration),
    virtual_clock: bool,
) -> Result<bool, EngineError> {
    let clock_state = RefCell::new(RateLimitState::new(
        Duration::from_millis(opts.request_delay_ms),
        sleep,
        virtual_clock,
    ));
    let rate_limited = RateLimitedTransport {
        inner: transport,
        state: &clock_state,
    };

    let robots_outcome = fetch_robots(&rate_limited, scope);
    let failure_reason = robots_failure_reason(&robots_outcome);
    let policy = robots::policy_from_outcome(robots_outcome, ROBOTS_USER_AGENT_TOKEN);
    if matches!(policy, RobotsPolicy::DenyAll) {
        let reason = failure_reason.unwrap_or_else(|| "robots.txt unavailable".to_string());
        return Err(EngineError::Crawl(CrawlError::RobotsUnavailable(reason)));
    }

    let robots_delay = policy.crawl_delay().unwrap_or(Duration::ZERO);
    let effective_delay = Duration::from_millis(opts.request_delay_ms).max(robots_delay);
    clock_state.borrow_mut().min_delay = effective_delay;

    let fetch_opts = FetchOptions {
        force: opts.force,
        max_retries: opts.fetch.max_retries,
        backoff_base_ms: opts.fetch.backoff_base_ms,
    };

    let mut queue: VecDeque<(Url, u32)> = VecDeque::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut processed_canonicals: HashSet<String> = HashSet::new();

    for seed in seed_urls {
        if visited.insert(seed.as_str().to_string()) {
            queue.push_back((seed, 0));
        }
    }

    let mut pages_limit_reached = false;

    while let Some((url, depth)) = queue.pop_front() {
        if depth > opts.max_depth {
            continue;
        }
        if processed_canonicals.contains(url.as_str()) {
            continue;
        }

        let path_q = path_and_query(&url);
        if !policy.is_allowed(&path_q) {
            if !opts.dry_run
                && let Some(doc_id) = find_document_id(conn, url.as_str())?
            {
                set_status(
                    conn,
                    doc_id,
                    DocumentStatus::Disallowed,
                    Some(StatusReason::Robots),
                    run_id,
                )?;
            }
            counters.disallowed += 1;
            progress(&CrawlEvent {
                url: url.to_string(),
                depth,
                outcome: PageOutcome::Disallowed,
                detail: Some("disallowed by robots.txt".to_string()),
            });
            continue;
        }

        if counters.visited >= u64::from(opts.max_pages) {
            pages_limit_reached = true;
            break;
        }

        let existing_doc_id = find_document_id(conn, url.as_str())?;
        let validators = if !opts.force
            && let Some(doc_id) = existing_doc_id
        {
            let (status, etag, last_modified) = document_status_and_validators(conn, doc_id)?;
            if status == DocumentStatus::Active {
                Validators {
                    etag,
                    last_modified,
                }
            } else {
                Validators::default()
            }
        } else {
            Validators::default()
        };

        counters.visited += 1;

        let fetch_outcome = fetch_page_with_sleeper(
            &rate_limited,
            scope,
            &url,
            &validators,
            &fetch_opts,
            &mut |d| clock_state.borrow_mut().sleep_and_advance(d),
        );

        match fetch_outcome {
            FetchOutcome::NotModified { .. } => {
                if let Some(doc_id) = existing_doc_id {
                    if !opts.dry_run {
                        mark_not_modified(conn, doc_id, run_id)?;
                    }
                    let known_links = links_of(conn, doc_id)?;
                    enqueue_normalized_links(
                        scope,
                        &known_links,
                        depth,
                        opts.max_depth,
                        &mut visited,
                        &mut queue,
                    );
                }
                processed_canonicals.insert(url.as_str().to_string());
                counters.not_modified += 1;
                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: PageOutcome::NotModified,
                    detail: None,
                });
            }
            FetchOutcome::Gone { status } => {
                if !opts.dry_run
                    && let Some(doc_id) = existing_doc_id
                {
                    let reason = if status == 410 {
                        StatusReason::Http410
                    } else {
                        StatusReason::Http404
                    };
                    set_status(conn, doc_id, DocumentStatus::Missing, Some(reason), run_id)?;
                }
                counters.missing += 1;
                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: PageOutcome::Missing,
                    detail: Some(format!("HTTP {status}")),
                });
            }
            FetchOutcome::Failed { reason } => {
                counters.failed += 1;
                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: PageOutcome::Failed,
                    detail: Some(reason),
                });
            }
            FetchOutcome::RedirectRejected { to, reason } => {
                counters.skipped += 1;
                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: PageOutcome::Skipped,
                    detail: Some(format!("redirect rejected ({to}): {reason}")),
                });
            }
            FetchOutcome::NotHtml { content_type } => {
                counters.skipped += 1;
                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: PageOutcome::Skipped,
                    detail: Some(format!("non-HTML content-type `{content_type}`")),
                });
            }
            FetchOutcome::Page {
                final_url,
                status,
                body,
                etag,
                last_modified,
                x_robots_tag,
            } => {
                let extracted = match extract::extract(&body, &opts.extract) {
                    Ok(page) => page,
                    Err(err @ (ExtractError::NoMainContent | ExtractError::EmptyContent)) => {
                        tracing::warn!(url = %final_url, error = %err, "skipping page with no extractable content");
                        counters.skipped += 1;
                        progress(&CrawlEvent {
                            url: url.to_string(),
                            depth,
                            outcome: PageOutcome::Skipped,
                            detail: Some(err.to_string()),
                        });
                        continue;
                    }
                    Err(ExtractError::InvalidSelector(sel)) => {
                        return Err(EngineError::Crawl(CrawlError::Extract(format!(
                            "invalid CSS selector `{sel}`"
                        ))));
                    }
                };

                let header_robots = x_robots_tag
                    .as_deref()
                    .map(extract::parse_robots_directives)
                    .unwrap_or_default();
                let noindex = extracted.robots.noindex || header_robots.noindex;
                let nofollow = extracted.robots.nofollow || header_robots.nofollow;

                let normalized_links =
                    collect_normalized_links(scope, &final_url, &extracted.links);

                if noindex {
                    if !opts.dry_run {
                        let target_id = match find_document_id(conn, final_url.as_str())? {
                            Some(id) => Some(id),
                            None => existing_doc_id,
                        };
                        if let Some(doc_id) = target_id {
                            set_status(
                                conn,
                                doc_id,
                                DocumentStatus::Disallowed,
                                Some(StatusReason::Noindex),
                                run_id,
                            )?;
                        }
                    }
                    if !nofollow && depth < opts.max_depth {
                        for link in normalized_links {
                            if visited.insert(link.as_str().to_string()) {
                                queue.push_back((link, depth + 1));
                            }
                        }
                    }
                    counters.disallowed += 1;
                    progress(&CrawlEvent {
                        url: url.to_string(),
                        depth,
                        outcome: PageOutcome::Disallowed,
                        detail: Some("noindex".to_string()),
                    });
                    continue;
                }

                let canonical_url = extracted
                    .canonical
                    .as_deref()
                    .and_then(|raw| scope.normalize(Some(&final_url), raw).ok())
                    .unwrap_or_else(|| final_url.clone());

                if processed_canonicals.contains(canonical_url.as_str()) {
                    if !opts.dry_run
                        && let Some(doc_id) = find_document_id(conn, canonical_url.as_str())?
                    {
                        if final_url != url {
                            add_alias(conn, url.as_str(), doc_id, AliasKind::Redirect)?;
                        }
                        if canonical_url != final_url {
                            add_alias(conn, final_url.as_str(), doc_id, AliasKind::Canonical)?;
                        }
                    }
                    counters.skipped += 1;
                    progress(&CrawlEvent {
                        url: url.to_string(),
                        depth,
                        outcome: PageOutcome::Skipped,
                        detail: Some(format!("duplicate canonical URL {canonical_url}")),
                    });
                    continue;
                }

                let raw_sha256 = sha256_hex(body.as_bytes());
                let chunks = chunk::chunk_document(
                    canonical_url.as_str(),
                    &extracted.title,
                    &extracted.blocks,
                    &opts.chunking,
                )
                .map_err(|err| CrawlError::Chunking(err.to_string()))?;

                let page_outcome = if opts.dry_run {
                    classify_dry_run_outcome(conn, canonical_url.as_str(), &extracted.clean_sha256)?
                } else {
                    persist_page(
                        conn,
                        run_id,
                        &url,
                        &final_url,
                        &canonical_url,
                        &extracted,
                        &raw_sha256,
                        status,
                        etag.as_deref(),
                        last_modified.as_deref(),
                        &chunks,
                        &normalized_links,
                    )?
                };

                match page_outcome {
                    PageOutcome::New => counters.new += 1,
                    PageOutcome::Updated => counters.updated += 1,
                    PageOutcome::Unchanged => counters.unchanged += 1,
                    _ => {}
                }

                processed_canonicals.insert(canonical_url.as_str().to_string());
                visited.insert(final_url.as_str().to_string());
                visited.insert(canonical_url.as_str().to_string());

                if !nofollow && depth < opts.max_depth {
                    for link in normalized_links {
                        if visited.insert(link.as_str().to_string()) {
                            queue.push_back((link, depth + 1));
                        }
                    }
                }

                progress(&CrawlEvent {
                    url: url.to_string(),
                    depth,
                    outcome: page_outcome,
                    detail: None,
                });
            }
        }
    }

    Ok(pages_limit_reached)
}

#[allow(clippy::too_many_arguments)]
fn persist_page(
    conn: &Connection,
    run_id: i64,
    requested_url: &Url,
    final_url: &Url,
    canonical_url: &Url,
    extracted: &extract::ExtractedPage,
    raw_sha256: &str,
    status: u16,
    etag: Option<&str>,
    last_modified: Option<&str>,
    chunks: &[Chunk],
    normalized_links: &[Url],
) -> Result<PageOutcome, StorageError> {
    let page_record = PageRecord {
        canonical_url: canonical_url.as_str(),
        title: &extracted.title,
        description: extracted.description.as_deref(),
        breadcrumbs: extracted.breadcrumbs.as_deref(),
        clean_text: &extracted.clean_text,
        raw_sha256,
        clean_sha256: &extracted.clean_sha256,
        http_status: status,
        etag,
        last_modified,
    };
    let chunk_records: Vec<ChunkRecord<'_>> = chunks
        .iter()
        .map(|c| ChunkRecord {
            index: c.index,
            heading: c.heading.as_deref(),
            section_path: &c.section_path,
            content: &c.content,
            char_count: c.char_count,
            token_estimate: c.token_estimate,
            chunk_hash: &c.chunk_hash,
            stable_chunk_id: &c.stable_chunk_id,
        })
        .collect();
    let link_strings: Vec<String> = normalized_links
        .iter()
        .map(|u| u.as_str().to_string())
        .collect();

    let mut aliases: Vec<(&str, AliasKind)> = Vec::new();
    if final_url != requested_url {
        aliases.push((requested_url.as_str(), AliasKind::Redirect));
    }
    if canonical_url != final_url {
        aliases.push((final_url.as_str(), AliasKind::Canonical));
    }

    let upsert = store_crawled_page(
        conn,
        run_id,
        &page_record,
        &chunk_records,
        &link_strings,
        &aliases,
    )?;

    Ok(match upsert {
        UpsertOutcome::Inserted { .. } => PageOutcome::New,
        UpsertOutcome::Updated { .. } => PageOutcome::Updated,
        UpsertOutcome::Unchanged { .. } => PageOutcome::Unchanged,
    })
}

fn classify_dry_run_outcome(
    conn: &Connection,
    canonical_url: &str,
    clean_sha256: &str,
) -> Result<PageOutcome, StorageError> {
    let existing = find_document_status_and_hash(conn, canonical_url)?;
    match existing {
        None => Ok(PageOutcome::New),
        Some((_, DocumentStatus::Active, existing_hash)) if existing_hash == clean_sha256 => {
            Ok(PageOutcome::Unchanged)
        }
        Some(_) => Ok(PageOutcome::Updated),
    }
}

fn validate_and_normalize_seeds(
    scope: &ScopePolicy,
    raw_seeds: &[String],
) -> Result<Vec<Url>, CrawlError> {
    if raw_seeds.is_empty() {
        return Err(CrawlError::Seed {
            url: String::new(),
            reason: "no seed URLs provided".to_string(),
        });
    }
    let mut seen = HashSet::with_capacity(raw_seeds.len());
    let mut normalized = Vec::with_capacity(raw_seeds.len());
    for raw in raw_seeds {
        let url = scope.normalize(None, raw).map_err(|err| CrawlError::Seed {
            url: raw.clone(),
            reason: err.to_string(),
        })?;
        if seen.insert(url.as_str().to_string()) {
            normalized.push(url);
        }
    }
    Ok(normalized)
}

fn collect_normalized_links(scope: &ScopePolicy, base: &Url, raw_links: &[String]) -> Vec<Url> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in raw_links {
        if let Ok(url) = scope.normalize(Some(base), raw)
            && seen.insert(url.as_str().to_string())
        {
            out.push(url);
        }
    }
    out
}

fn enqueue_normalized_links(
    scope: &ScopePolicy,
    raw_links: &[String],
    parent_depth: u32,
    max_depth: u32,
    visited: &mut HashSet<String>,
    queue: &mut VecDeque<(Url, u32)>,
) {
    if parent_depth >= max_depth {
        return;
    }
    for raw in raw_links {
        if let Ok(url) = scope.normalize(None, raw)
            && visited.insert(url.as_str().to_string())
        {
            queue.push_back((url, parent_depth + 1));
        }
    }
}

fn path_and_query(url: &Url) -> String {
    match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    }
}

fn robots_failure_reason(outcome: &RobotsFetchOutcome) -> Option<String> {
    match outcome {
        RobotsFetchOutcome::Fetched { .. } | RobotsFetchOutcome::NotFound => None,
        RobotsFetchOutcome::OtherClientError(status) | RobotsFetchOutcome::ServerError(status) => {
            Some(format!("robots.txt returned HTTP {status}"))
        }
        RobotsFetchOutcome::Network => Some("network error fetching robots.txt".to_string()),
        RobotsFetchOutcome::Timeout => Some("timed out fetching robots.txt".to_string()),
        RobotsFetchOutcome::CrossOriginRedirect => {
            Some("robots.txt redirected to another origin".to_string())
        }
    }
}

struct RateLimitState<'a> {
    min_delay: Duration,
    last_request: Option<Duration>,
    virtual_now: Duration,
    real_epoch: Instant,
    virtual_clock: bool,
    sleep: &'a mut dyn FnMut(Duration),
}

impl<'a> RateLimitState<'a> {
    fn new(min_delay: Duration, sleep: &'a mut dyn FnMut(Duration), virtual_clock: bool) -> Self {
        Self {
            min_delay,
            last_request: None,
            virtual_now: Duration::ZERO,
            real_epoch: Instant::now(),
            virtual_clock,
            sleep,
        }
    }

    fn now(&self) -> Duration {
        if self.virtual_clock {
            self.virtual_now
        } else {
            self.real_epoch.elapsed()
        }
    }

    fn sleep_and_advance(&mut self, duration: Duration) {
        if !duration.is_zero() {
            (self.sleep)(duration);
            if self.virtual_clock {
                self.virtual_now = self.virtual_now.saturating_add(duration);
            }
        }
    }

    fn wait_before_request(&mut self) {
        if let Some(prev) = self.last_request
            && !self.min_delay.is_zero()
        {
            let elapsed = self.now().saturating_sub(prev);
            if elapsed < self.min_delay {
                let remaining = self.min_delay.saturating_sub(elapsed);
                self.sleep_and_advance(remaining);
            }
        }
        self.last_request = Some(self.now());
    }
}

struct RateLimitedTransport<'a, 'b> {
    inner: &'a dyn Transport,
    state: &'a RefCell<RateLimitState<'b>>,
}

impl Transport for RateLimitedTransport<'_, '_> {
    fn get(&self, url: &Url, headers: &[(&str, String)]) -> Result<RawResponse, TransportError> {
        self.state.borrow_mut().wait_before_request();
        self.inner.get(url, headers)
    }
}
