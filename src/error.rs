use thiserror::Error;

use crate::config::DataCenter;

/// Structured error type for `s247`.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Invalid data center '{0}'. Expected one of: com, in, eu, au, jp, cn")]
    InvalidDataCenter(String),

    #[error(
        "Missing Zoho OAuth client credentials. Provide them via:\n  \
         1. CLI flags: s247 auth login --client-id <ID> --client-secret <SECRET>\n  \
         2. Environment variables: S247_CLIENT_ID and S247_CLIENT_SECRET\n  \
         3. Config file: {config_path}"
    )]
    MissingClientCredentials { config_path: String },

    #[error("Not authenticated. Run `s247 auth login` in your terminal first.")]
    NotAuthenticated,

    #[error("Stored token bundle has no refresh token. Run `s247 auth login` to re-authenticate.")]
    MissingRefreshToken,

    #[error("OAuth state parameter mismatch; possible CSRF attempt or stale callback.")]
    OAuthStateMismatch,

    #[error("OAuth login timed out after {0} seconds waiting for browser callback.")]
    OAuthTimeout(u64),

    #[error("OAuth authorization rejected ({error}): {description}")]
    OAuthRejected { error: String, description: String },

    #[error("Zoho OAuth token exchange failed: {0}")]
    OAuthExchange(String),

    #[error("Token store error: {0}")]
    TokenStore(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP request error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON serialization/deserialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML parse error: {0}")]
    TomlDeserialize(#[from] toml::de::Error),

    #[error("TOML serialize error: {0}")]
    TomlSerialize(#[from] toml::ser::Error),

    #[error("URL parse error: {0}")]
    UrlParse(#[from] url::ParseError),

    #[error("Site24x7 API error (code {code}): {message}")]
    ApiError { code: i64, message: String },

    #[error("HTTP {status} from Site24x7 API: {body}")]
    HttpStatus { status: u16, body: String },

    #[error(
        "HTTP {status} from Site24x7 write API ({path}): missing write OAuth scopes or insufficient permissions. Re-authenticate with: s247 auth login --write --dc {dc}. Response: {body}"
    )]
    InsufficientWriteScope {
        status: u16,
        path: String,
        dc: DataCenter,
        body: String,
    },

    #[error("Rate limited / API quota exceeded: {0}")]
    RateLimited(String),

    #[error("Resource not found: {0}")]
    ResourceNotFound(String),

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}
