use thiserror::Error;

/// Errors that stop a crawl run (`s247 update`). Per-page failures are counted in the run
/// summary instead and do not use this type.
#[derive(Debug, Error)]
pub enum CrawlError {
    #[error("invalid crawl scope: {0}")]
    Scope(String),

    #[error("invalid seed URL {url}: {reason}")]
    Seed { url: String, reason: String },

    #[error("failed to build the HTTP client: {0}")]
    Client(String),

    #[error("robots.txt could not be fetched, so crawling is blocked (fail closed): {0}")]
    RobotsUnavailable(String),

    #[error("invalid chunking configuration: {0}")]
    Chunking(String),

    #[error("invalid HTML extraction configuration: {0}")]
    Extract(String),
}
