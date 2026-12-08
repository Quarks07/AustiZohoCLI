pub mod chat;
pub mod embed;

use std::error::Error as StdError;
use std::io::{self, Read};
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde::Deserialize;
use thiserror::Error;

/// Default loopback Ollama endpoint URL.
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";

/// Maximum HTTP response body size accepted from Ollama (1 MiB).
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// Errors produced when validating an Ollama endpoint URL.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum EndpointError {
    #[error("URL must not be empty")]
    Empty,

    #[error("malformed URL: {0}")]
    InvalidUrl(String),

    #[error("unsupported scheme {0:?}; expected http or https")]
    InvalidScheme(String),

    #[error("URL must not contain user info")]
    UserInfoPresent,

    #[error("Ollama must be on loopback (127.0.0.1, ::1, or localhost)")]
    NotLoopback,

    #[error("URL must not have a path (found {0:?})")]
    NonRootPath(String),

    #[error("URL must not contain a query string")]
    QueryPresent,

    #[error("URL must not contain a fragment")]
    FragmentPresent,
}

/// Validated, normalized loopback-only Ollama base endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaEndpoint {
    url: reqwest::Url,
    normalized: String,
}

impl OllamaEndpoint {
    /// Parses and validates an Ollama base URL against the loopback-only policy.
    pub fn parse(raw: &str) -> Result<Self, EndpointError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(EndpointError::Empty);
        }
        if trimmed.chars().any(char::is_whitespace) {
            return Err(EndpointError::InvalidUrl(
                "URL must not contain whitespace".to_owned(),
            ));
        }

        // Catch bare `@` in authority (e.g. `http://@127.0.0.1:11434`) before URL normalization.
        if let Some((_, after_scheme)) = trimmed.split_once("://") {
            let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
            if authority.contains('@') {
                return Err(EndpointError::UserInfoPresent);
            }
        }

        let parsed =
            reqwest::Url::parse(trimmed).map_err(|e| EndpointError::InvalidUrl(e.to_string()))?;

        match parsed.scheme() {
            "http" | "https" => {}
            other => return Err(EndpointError::InvalidScheme(other.to_owned())),
        }

        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(EndpointError::UserInfoPresent);
        }

        if !matches!(parsed.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")) {
            return Err(EndpointError::NotLoopback);
        }

        if !matches!(parsed.path(), "" | "/") {
            return Err(EndpointError::NonRootPath(parsed.path().to_owned()));
        }

        if parsed.query().is_some() {
            return Err(EndpointError::QueryPresent);
        }

        if parsed.fragment().is_some() {
            return Err(EndpointError::FragmentPresent);
        }

        let normalized = parsed.as_str().trim_end_matches('/').to_owned();
        Ok(Self {
            url: parsed,
            normalized,
        })
    }

    /// Returns the normalized base URL string (without trailing slash).
    pub fn as_str(&self) -> &str {
        &self.normalized
    }

    /// Safely joins a relative or root-relative API path onto this base URL.
    pub fn url_for(&self, path: &str) -> Result<reqwest::Url, EndpointError> {
        self.url
            .join(path)
            .map_err(|e| EndpointError::InvalidUrl(e.to_string()))
    }

    /// Returns the explicit loopback socket address when the host is `localhost`.
    pub fn localhost_resolve_addr(&self) -> Option<SocketAddr> {
        if self.url.host_str() == Some("localhost") {
            let port = self.url.port_or_known_default()?;
            Some(SocketAddr::from(([127, 0, 0, 1], port)))
        } else {
            None
        }
    }
}

/// Timeouts applied to Ollama probes and inference/embedding requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    pub probe: Duration,
    pub request: Duration,
}

/// Version metadata returned by Ollama `GET /api/version`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct VersionInfo {
    pub version: String,
}

/// Model entry returned by Ollama `GET /api/tags`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub name: String,
    pub digest: Option<String>,
}

/// Errors produced by `OllamaClient`.
#[derive(Debug, Error)]
pub enum OllamaError {
    #[error("failed to build Ollama HTTP client: {0}")]
    ClientBuild(String),

    #[error("invalid Ollama path: {0}")]
    Endpoint(#[from] EndpointError),

    #[error("not reachable ({0})")]
    Unreachable(String),

    #[error("unexpected redirect (HTTP {status}), not followed")]
    Redirect { status: u16 },

    #[error("HTTP {status}")]
    Http { status: u16 },

    #[error("invalid response from Ollama: {0}")]
    InvalidResponse(String),

    #[error("Ollama reported an error: {0}")]
    Server(String),

    #[error("failed to write streamed output: {0}")]
    Output(#[source] std::io::Error),
}

#[derive(Debug, Deserialize)]
struct RawTagsResponse {
    models: Vec<RawTagModel>,
}

#[derive(Debug, Deserialize)]
struct RawTagModel {
    name: Option<String>,
    model: Option<String>,
    digest: Option<String>,
}

/// Blocking, loopback-only HTTP client for Ollama.
#[derive(Debug, Clone)]
pub struct OllamaClient {
    endpoint: OllamaEndpoint,
    client: reqwest::blocking::Client,
    probe_timeout: Duration,
}

impl OllamaClient {
    /// Builds an `OllamaClient` strictly from a validated `OllamaEndpoint`.
    pub fn new(endpoint: &OllamaEndpoint, timeouts: Timeouts) -> Result<Self, OllamaError> {
        let user_agent = concat!("s247/", env!("CARGO_PKG_VERSION"));
        let mut builder = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(timeouts.probe)
            .timeout(timeouts.request)
            .user_agent(user_agent);

        if let Some(addr) = endpoint.localhost_resolve_addr() {
            builder = builder.resolve("localhost", addr);
        }

        let client = builder
            .build()
            .map_err(|err| OllamaError::ClientBuild(err.to_string()))?;

        Ok(Self {
            endpoint: endpoint.clone(),
            client,
            probe_timeout: timeouts.probe,
        })
    }

    /// Returns the validated endpoint this client talks to.
    pub fn endpoint(&self) -> &OllamaEndpoint {
        &self.endpoint
    }

    /// Queries `GET /api/version`.
    pub fn version(&self) -> Result<VersionInfo, OllamaError> {
        let body = self.get_capped("/api/version", self.probe_timeout)?;
        let info: VersionInfo = serde_json::from_slice(&body)
            .map_err(|err| OllamaError::InvalidResponse(format!("malformed JSON: {err}")))?;
        if info.version.trim().is_empty() {
            return Err(OllamaError::InvalidResponse(
                "missing version field".to_owned(),
            ));
        }
        Ok(info)
    }

    /// Queries `GET /api/tags` and returns installed models.
    pub fn list_models(&self) -> Result<Vec<ModelInfo>, OllamaError> {
        let body = self.get_capped("/api/tags", self.probe_timeout)?;
        let raw: RawTagsResponse = serde_json::from_slice(&body)
            .map_err(|err| OllamaError::InvalidResponse(format!("malformed JSON: {err}")))?;
        let mut models = Vec::with_capacity(raw.models.len());
        for entry in raw.models {
            let name = entry
                .name
                .or(entry.model)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    OllamaError::InvalidResponse("model entry missing name".to_owned())
                })?;
            models.push(ModelInfo {
                name,
                digest: entry.digest,
            });
        }
        Ok(models)
    }

    fn get_capped(&self, path: &str, timeout: Duration) -> Result<Vec<u8>, OllamaError> {
        let url = self.endpoint.url_for(path)?;
        let started = Instant::now();
        let response = match self.client.get(url).timeout(timeout).send() {
            Ok(resp) => resp,
            Err(err) => {
                let elapsed_ms = started.elapsed().as_millis();
                tracing::debug!(
                    method = "GET",
                    path,
                    elapsed_ms,
                    error = %err,
                    "ollama request failed"
                );
                return Err(classify_send_error(&err));
            }
        };

        let status = response.status();
        let elapsed_ms = started.elapsed().as_millis();
        tracing::debug!(
            method = "GET",
            path,
            status = status.as_u16(),
            elapsed_ms,
            "ollama request completed"
        );

        if status.is_redirection() {
            return Err(OllamaError::Redirect {
                status: status.as_u16(),
            });
        }
        if !status.is_success() {
            return Err(OllamaError::Http {
                status: status.as_u16(),
            });
        }
        if response
            .content_length()
            .is_some_and(|len| len > MAX_RESPONSE_BYTES as u64)
        {
            return Err(OllamaError::InvalidResponse(format!(
                "response exceeded {MAX_RESPONSE_BYTES} byte limit"
            )));
        }

        let mut buf = Vec::new();
        let mut limited = response.take((MAX_RESPONSE_BYTES + 1) as u64);
        if let Err(err) = limited.read_to_end(&mut buf) {
            if err.kind() == io::ErrorKind::TimedOut {
                return Err(OllamaError::Unreachable("timed out".to_owned()));
            }
            return Err(OllamaError::InvalidResponse(format!(
                "failed to read response body: {err}"
            )));
        }
        if buf.len() > MAX_RESPONSE_BYTES {
            return Err(OllamaError::InvalidResponse(format!(
                "response exceeded {MAX_RESPONSE_BYTES} byte limit"
            )));
        }
        Ok(buf)
    }
}

fn classify_send_error(err: &reqwest::Error) -> OllamaError {
    if err.is_redirect() {
        return OllamaError::Redirect { status: 302 };
    }
    if err.is_timeout() || has_io_error_kind(err, io::ErrorKind::TimedOut) {
        return OllamaError::Unreachable("timed out".to_owned());
    }
    if has_io_error_kind(err, io::ErrorKind::ConnectionRefused) {
        return OllamaError::Unreachable("connection refused".to_owned());
    }
    if err.is_connect() {
        return OllamaError::Unreachable(format!("connection failed: {err}"));
    }
    OllamaError::InvalidResponse(err.to_string())
}

fn has_io_error_kind(err: &(dyn StdError + 'static), target: io::ErrorKind) -> bool {
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    while let Some(node) = current {
        if let Some(io_err) = node.downcast_ref::<io::Error>()
            && io_err.kind() == target
        {
            return true;
        }
        current = node.source();
    }
    false
}

/// Checks whether a configured model name matches an installed model entry.
///
/// An untagged configured name such as `llama3.2` matches `llama3.2` or `llama3.2:latest`,
/// and does not match other tags like `llama3.2:1b`.
/// A configured name with an explicit tag matches only that exact tag.
pub fn model_matches(configured: &str, installed: &str) -> bool {
    let configured = configured.trim();
    let installed = installed.trim();
    if configured.is_empty() || installed.is_empty() {
        return false;
    }

    let has_tag = configured
        .rsplit('/')
        .next()
        .is_some_and(|tail| tail.contains(':'));
    if has_tag {
        installed == configured
    } else {
        installed == configured || installed.strip_prefix(configured) == Some(":latest")
    }
}

/// Returns true if any installed model satisfies `configured`.
pub fn has_model(models: &[ModelInfo], configured: &str) -> bool {
    models.iter().any(|m| model_matches(configured, &m.name))
}

#[cfg(test)]
mod tests {
    use super::{ModelInfo, OllamaEndpoint, has_model, model_matches};

    #[test]
    fn accepts_valid_loopback_urls_and_normalizes() {
        let valid = [
            ("http://127.0.0.1:11434", "http://127.0.0.1:11434"),
            ("http://localhost:11434", "http://localhost:11434"),
            ("http://[::1]:11434", "http://[::1]:11434"),
            ("http://127.0.0.1:11434/", "http://127.0.0.1:11434"),
            ("https://localhost:8443", "https://localhost:8443"),
            ("http://LOCALHOST:11434", "http://localhost:11434"),
        ];
        for (input, expected) in valid {
            let endpoint =
                OllamaEndpoint::parse(input).unwrap_or_else(|e| panic!("{input} failed: {e}"));
            assert_eq!(endpoint.as_str(), expected, "input={input}");
        }
    }

    #[test]
    fn rejects_non_loopback_and_malformed_urls() {
        let invalid = [
            "http://192.168.1.3:11434",
            "http://example.com",
            "http://127.0.0.2:11434",
            "http://user:pw@127.0.0.1:11434",
            "http://@127.0.0.1:11434",
            "http://127.0.0.1:11434/api",
            "http://127.0.0.1:11434?x=1",
            "http://127.0.0.1:11434#f",
            "ftp://127.0.0.1",
            "127.0.0.1:11434",
            "http://localhost.example.com",
            "http://0.0.0.0:11434",
            "",
        ];
        for input in invalid {
            let res = OllamaEndpoint::parse(input);
            assert!(res.is_err(), "expected {input:?} to be rejected");
        }
    }

    #[test]
    fn url_for_joins_paths_and_resolves_localhost() {
        let ep = OllamaEndpoint::parse("http://LOCALHOST:11434/").expect("parse");
        let joined = ep.url_for("/api/version").expect("join");
        assert_eq!(joined.as_str(), "http://localhost:11434/api/version");
        assert_eq!(
            ep.localhost_resolve_addr(),
            Some("127.0.0.1:11434".parse().expect("addr"))
        );

        let ip_ep = OllamaEndpoint::parse("http://127.0.0.1:11434").expect("parse");
        assert_eq!(ip_ep.localhost_resolve_addr(), None);
    }

    #[test]
    fn model_presence_matching_rules() {
        assert!(model_matches("llama3.2", "llama3.2"));
        assert!(model_matches("llama3.2", "llama3.2:latest"));
        assert!(!model_matches("llama3.2", "llama3.2:1b"));
        assert!(!model_matches("llama3.2", "llama3.20:latest"));

        assert!(model_matches("qwen3.5:4b", "qwen3.5:4b"));
        assert!(!model_matches("qwen3.5:4b", "qwen3.5:latest"));
        assert!(!model_matches("llama3.2:latest", "llama3.2"));
        assert!(model_matches(
            "registry:5000/org/model",
            "registry:5000/org/model:latest"
        ));

        let installed = vec![
            ModelInfo {
                name: "nomic-embed-text:latest".to_owned(),
                digest: None,
            },
            ModelInfo {
                name: "llama3.2:1b".to_owned(),
                digest: None,
            },
        ];
        assert!(has_model(&installed, "nomic-embed-text"));
        assert!(!has_model(&installed, "llama3.2"));
        assert!(has_model(&installed, "llama3.2:1b"));
    }
}
