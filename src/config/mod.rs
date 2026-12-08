pub mod paths;

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use thiserror::Error;

use crate::env::EnvSnapshot;
use crate::ollama::{DEFAULT_OLLAMA_URL, EndpointError, OllamaEndpoint};

use self::paths::{
    AppPaths, build_app_paths, platform_project_dirs, resolve_against_cwd, resolve_config_dir_with,
    resolve_data_dir_with,
};

const DEFAULT_EMBEDDING_MODEL: &str = "nomic-embed-text";
const DEFAULT_CHAT_MODEL: &str = "llama3.2";
const DEFAULT_PROBE_TIMEOUT_SECS: u64 = 3;
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 300;
const DEFAULT_SEED_URL: &str = "https://www.site24x7.com/help/";
const DEFAULT_ALLOWED_HOST: &str = "www.site24x7.com";
const DEFAULT_ALLOWED_PATH_PREFIX: &str = "/help/";
const DEFAULT_MAX_PAGES: u32 = 500;
const DEFAULT_MAX_DEPTH: u32 = 6;
const DEFAULT_REQUEST_DELAY_MS: u64 = 1000;
const DEFAULT_TARGET_CHARS: usize = 1500;
const DEFAULT_MAX_CHARS: usize = 2000;
const DEFAULT_MIN_CHARS: usize = 250;
const DEFAULT_OVERLAP_CHARS: usize = 200;
const DEFAULT_RESPECT_HEADINGS: bool = true;
const DEFAULT_TOP_K: u32 = 5;
/// Calibrated with scripts/eval.py on the real docs: on-topic top scores >= 0.755, off-topic <= 0.654.
const DEFAULT_MIN_SCORE: f64 = 0.70;
const DEFAULT_CLAUDE_COMMAND: &str = "claude";
const DEFAULT_CLAUDE_TIMEOUT_SECS: u64 = 60;

/// Configured LLM backend routing mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LlmBackend {
    #[default]
    Auto,
    Claude,
    Ollama,
}

impl LlmBackend {
    /// Returns the lowercase string name for this backend mode.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Claude => "claude",
            Self::Ollama => "ollama",
        }
    }

    fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "claude" => Some(Self::Claude),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }
}

impl fmt::Display for LlmBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// CLI flags that override configuration loading.
#[derive(Debug, Clone, Default)]
pub struct CliConfigOverrides {
    pub config_path: Option<PathBuf>,
    pub data_dir: Option<String>,
    pub ollama_url: Option<String>,
    pub backend: Option<LlmBackend>,
    pub local_only: bool,
}

/// Errors produced while locating, parsing, merging, or validating configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file not found: {} (from --config)", path.display())]
    ExplicitFileNotFound { path: PathBuf },

    #[error("failed to read config file {}: {source}", path.display())]
    ReadFile { path: PathBuf, source: io::Error },

    #[error("failed to parse config file {}: {source}", path.display())]
    ParseFile {
        path: PathBuf,
        source: toml::de::Error,
    },

    #[error("invalid {key} {value:?} from {origin}: {reason}")]
    InvalidUrl {
        key: &'static str,
        value: String,
        origin: String,
        reason: EndpointError,
    },

    #[error("invalid {key} {value:?} from {origin}: {reason}")]
    InvalidValue {
        key: &'static str,
        value: String,
        origin: String,
        reason: String,
    },

    #[error("cannot determine platform {kind} directory; set {env_var}")]
    MissingPlatformDir {
        kind: &'static str,
        env_var: &'static str,
    },

    #[error("failed to determine current working directory: {0}")]
    CurrentDir(io::Error),
}

/// Where a configuration value originated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Default,
    File,
    Env(&'static str),
    Flag(&'static str),
}

impl Source {
    /// Formats the origin including the config file path for error messages.
    fn error_origin(self, file_path: &Path) -> String {
        match self {
            Self::Default => "default".to_owned(),
            Self::File => format!("file {}", file_path.display()),
            Self::Env(var) => format!("env {var}"),
            Self::Flag(flag) => format!("flag {flag}"),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::File => f.write_str("file"),
            Self::Env(var) => write!(f, "env {var}"),
            Self::Flag(flag) => write!(f, "flag {flag}"),
        }
    }
}

/// Status of the configuration file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigFileState {
    Loaded,
    NotFound,
    LoadedExplicit,
}

/// Resolved configuration file metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConfigFileInfo {
    pub path: PathBuf,
    pub state: ConfigFileState,
}

/// Effective configuration values after layering and validation.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Config {
    pub ollama: OllamaConfig,
    pub llm: LlmConfig,
    pub paths: PathsConfig,
    pub crawl: CrawlConfig,
    pub chunking: ChunkingConfig,
    pub retrieval: RetrievalConfig,
}

impl Config {
    /// Returns the active LLM routing mode after applying the `local_only` compliance lock.
    pub fn effective_llm_backend(&self) -> LlmBackend {
        if self.llm.local_only {
            LlmBackend::Ollama
        } else {
            self.llm.backend
        }
    }
}

/// LLM routing and Claude CLI integration settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmConfig {
    pub backend: LlmBackend,
    pub local_only: bool,
    pub claude_command: String,
    pub claude_model: String,
    pub claude_timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            backend: LlmBackend::Auto,
            local_only: false,
            claude_command: DEFAULT_CLAUDE_COMMAND.to_owned(),
            claude_model: String::new(),
            claude_timeout_secs: DEFAULT_CLAUDE_TIMEOUT_SECS,
        }
    }
}

/// Ollama configuration section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaConfig {
    pub base_url: String,
    pub embedding_model: String,
    pub chat_model: String,
    pub probe_timeout_secs: u64,
    pub request_timeout_secs: u64,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_OLLAMA_URL.to_owned(),
            embedding_model: DEFAULT_EMBEDDING_MODEL.to_owned(),
            chat_model: DEFAULT_CHAT_MODEL.to_owned(),
            probe_timeout_secs: DEFAULT_PROBE_TIMEOUT_SECS,
            request_timeout_secs: DEFAULT_REQUEST_TIMEOUT_SECS,
        }
    }
}

/// Paths configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PathsConfig {
    pub data_dir: String,
}

/// Crawl configuration section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlConfig {
    pub seed_urls: Vec<String>,
    pub allowed_host: String,
    pub allowed_path_prefix: String,
    pub max_pages: u32,
    pub max_depth: u32,
    pub request_delay_ms: u64,
    pub user_agent: String,
}

impl Default for CrawlConfig {
    fn default() -> Self {
        Self {
            seed_urls: vec![DEFAULT_SEED_URL.to_owned()],
            allowed_host: DEFAULT_ALLOWED_HOST.to_owned(),
            allowed_path_prefix: DEFAULT_ALLOWED_PATH_PREFIX.to_owned(),
            max_pages: DEFAULT_MAX_PAGES,
            max_depth: DEFAULT_MAX_DEPTH,
            request_delay_ms: DEFAULT_REQUEST_DELAY_MS,
            user_agent: format!(
                "s247/{} (local documentation indexer)",
                env!("CARGO_PKG_VERSION")
            ),
        }
    }
}

/// Chunking configuration section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkingConfig {
    pub target_chars: usize,
    pub max_chars: usize,
    pub min_chars: usize,
    pub overlap_chars: usize,
    pub respect_headings: bool,
}

impl Default for ChunkingConfig {
    fn default() -> Self {
        Self {
            target_chars: DEFAULT_TARGET_CHARS,
            max_chars: DEFAULT_MAX_CHARS,
            min_chars: DEFAULT_MIN_CHARS,
            overlap_chars: DEFAULT_OVERLAP_CHARS,
            respect_headings: DEFAULT_RESPECT_HEADINGS,
        }
    }
}

/// Retrieval configuration section.
#[derive(Debug, Clone, PartialEq)]
pub struct RetrievalConfig {
    pub top_k: u32,
    pub min_score: f64,
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            top_k: DEFAULT_TOP_K,
            min_score: DEFAULT_MIN_SCORE,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialConfig {
    ollama: Option<PartialOllamaConfig>,
    llm: Option<PartialLlmConfig>,
    paths: Option<PartialPathsConfig>,
    crawl: Option<PartialCrawlConfig>,
    chunking: Option<PartialChunkingConfig>,
    retrieval: Option<PartialRetrievalConfig>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialLlmConfig {
    backend: Option<String>,
    local_only: Option<bool>,
    claude_command: Option<String>,
    claude_model: Option<String>,
    claude_timeout_secs: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialOllamaConfig {
    base_url: Option<String>,
    embedding_model: Option<String>,
    chat_model: Option<String>,
    probe_timeout_secs: Option<u64>,
    request_timeout_secs: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialPathsConfig {
    data_dir: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialCrawlConfig {
    seed_urls: Option<Vec<String>>,
    allowed_host: Option<String>,
    allowed_path_prefix: Option<String>,
    max_pages: Option<u32>,
    max_depth: Option<u32>,
    request_delay_ms: Option<u64>,
    user_agent: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialChunkingConfig {
    target_chars: Option<usize>,
    max_chars: Option<usize>,
    min_chars: Option<usize>,
    overlap_chars: Option<usize>,
    respect_headings: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartialRetrievalConfig {
    top_k: Option<u32>,
    min_score: Option<f64>,
}

/// Loaded effective configuration together with origins and resolved platform paths.
#[derive(Debug, Clone)]
pub struct ConfigReport {
    pub config_file: ConfigFileInfo,
    pub config: Config,
    pub endpoint: OllamaEndpoint,
    pub sources: BTreeMap<&'static str, Source>,
    pub paths: AppPaths,
}

/// JSON value and source entry for `config show --json`.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigValueEntry {
    pub value: serde_json::Value,
    pub source: String,
}

/// JSON representation of `config show --json`.
#[derive(Debug, Clone, Serialize)]
pub struct ConfigShowJson<'a> {
    pub config_file: &'a ConfigFileInfo,
    pub paths: &'a AppPaths,
    pub values: BTreeMap<&'static str, ConfigValueEntry>,
}

impl ConfigReport {
    /// Returns all effective config keys with their natural JSON values and sources.
    pub fn value_map(&self) -> BTreeMap<&'static str, ConfigValueEntry> {
        let mut map = BTreeMap::new();
        let pairs: [(&'static str, serde_json::Value); 25] = [
            ("ollama.base_url", json!(self.config.ollama.base_url)),
            (
                "ollama.embedding_model",
                json!(self.config.ollama.embedding_model),
            ),
            ("ollama.chat_model", json!(self.config.ollama.chat_model)),
            (
                "ollama.probe_timeout_secs",
                json!(self.config.ollama.probe_timeout_secs),
            ),
            (
                "ollama.request_timeout_secs",
                json!(self.config.ollama.request_timeout_secs),
            ),
            ("llm.backend", json!(self.config.llm.backend.as_str())),
            ("llm.local_only", json!(self.config.llm.local_only)),
            ("llm.claude_command", json!(self.config.llm.claude_command)),
            ("llm.claude_model", json!(self.config.llm.claude_model)),
            (
                "llm.claude_timeout_secs",
                json!(self.config.llm.claude_timeout_secs),
            ),
            ("paths.data_dir", json!(self.config.paths.data_dir)),
            ("crawl.seed_urls", json!(self.config.crawl.seed_urls)),
            ("crawl.allowed_host", json!(self.config.crawl.allowed_host)),
            (
                "crawl.allowed_path_prefix",
                json!(self.config.crawl.allowed_path_prefix),
            ),
            ("crawl.max_pages", json!(self.config.crawl.max_pages)),
            ("crawl.max_depth", json!(self.config.crawl.max_depth)),
            (
                "crawl.request_delay_ms",
                json!(self.config.crawl.request_delay_ms),
            ),
            ("crawl.user_agent", json!(self.config.crawl.user_agent)),
            (
                "chunking.target_chars",
                json!(self.config.chunking.target_chars),
            ),
            ("chunking.max_chars", json!(self.config.chunking.max_chars)),
            ("chunking.min_chars", json!(self.config.chunking.min_chars)),
            (
                "chunking.overlap_chars",
                json!(self.config.chunking.overlap_chars),
            ),
            (
                "chunking.respect_headings",
                json!(self.config.chunking.respect_headings),
            ),
            ("retrieval.top_k", json!(self.config.retrieval.top_k)),
            (
                "retrieval.min_score",
                json!(self.config.retrieval.min_score),
            ),
        ];

        for (key, value) in pairs {
            let source = self
                .sources
                .get(key)
                .copied()
                .unwrap_or(Source::Default)
                .to_string();
            map.insert(key, ConfigValueEntry { value, source });
        }
        map
    }

    /// Builds the serializable structure for `config show --json`.
    pub fn to_json(&self) -> ConfigShowJson<'_> {
        ConfigShowJson {
            config_file: &self.config_file,
            paths: &self.paths,
            values: self.value_map(),
        }
    }

    /// Formats the human-readable `config show` output.
    pub fn render_human(&self) -> String {
        let mut out = String::new();
        let state_label = match self.config_file.state {
            ConfigFileState::Loaded => "loaded",
            ConfigFileState::NotFound => "not found, using defaults",
            ConfigFileState::LoadedExplicit => "loaded via --config",
        };
        let _ = writeln!(
            out,
            "Config file: {} ({state_label})",
            self.config_file.path.display()
        );
        let _ = writeln!(out, "Config dir:  {}", self.paths.config_dir.display());
        let _ = writeln!(out, "Data dir:    {}", self.paths.data_dir.display());
        let _ = writeln!(out, "Database:    {}\n", self.paths.db_path.display());

        for (key, entry) in self.value_map() {
            let formatted_value = entry.value.to_string();
            let _ = writeln!(out, "{key} = {formatted_value}  ({})", entry.source);
        }
        out
    }
}

/// Loads, merges, and validates configuration from defaults, file, env, and CLI overrides.
pub fn load(
    overrides: &CliConfigOverrides,
    env: &EnvSnapshot,
) -> Result<ConfigReport, ConfigError> {
    let cwd = std::env::current_dir().map_err(ConfigError::CurrentDir)?;
    let project_dirs = platform_project_dirs();
    load_with(overrides, env, project_dirs.as_ref(), &cwd)
}

pub(crate) fn load_with(
    overrides: &CliConfigOverrides,
    env: &EnvSnapshot,
    project_dirs: Option<&directories::ProjectDirs>,
    cwd: &Path,
) -> Result<ConfigReport, ConfigError> {
    let config_dir = resolve_config_dir_with(env, project_dirs, cwd)?;

    let (config_file_path, explicit) = match &overrides.config_path {
        Some(path) => (resolve_against_cwd(path, cwd), true),
        None => (config_dir.join("config.toml"), false),
    };

    let (partial_file, file_state) = read_config_file(&config_file_path, explicit)?;

    let mut config = Config::default();
    let mut sources = default_sources();
    let mut raw_backend: Option<String> = None;
    let mut raw_local_only: Option<String> = None;

    if let Some(partial) = partial_file {
        apply_partial(&mut config, &mut sources, &mut raw_backend, partial);
    }

    apply_env(
        &mut config,
        &mut sources,
        &mut raw_backend,
        &mut raw_local_only,
        env,
    );
    apply_cli(&mut config, &mut sources, &mut raw_backend, overrides)?;

    let endpoint = validate_config(
        &mut config,
        &sources,
        &config_file_path,
        raw_backend.as_deref(),
        raw_local_only.as_deref(),
    )?;

    let data_dir_origin = source_of(&sources, "paths.data_dir").error_origin(&config_file_path);
    let data_dir =
        resolve_data_dir_with(&config.paths.data_dir, &data_dir_origin, project_dirs, cwd)?;

    let paths = build_app_paths(config_dir, data_dir);

    Ok(ConfigReport {
        config_file: ConfigFileInfo {
            path: config_file_path,
            state: file_state,
        },
        config,
        endpoint,
        sources,
        paths,
    })
}

fn read_config_file(
    path: &Path,
    explicit: bool,
) -> Result<(Option<PartialConfig>, ConfigFileState), ConfigError> {
    if explicit && path.as_os_str().is_empty() {
        return Err(ConfigError::ExplicitFileNotFound {
            path: path.to_path_buf(),
        });
    }
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let parsed: PartialConfig =
                toml::from_str(&raw).map_err(|source| ConfigError::ParseFile {
                    path: path.to_path_buf(),
                    source,
                })?;
            let state = if explicit {
                ConfigFileState::LoadedExplicit
            } else {
                ConfigFileState::Loaded
            };
            Ok((Some(parsed), state))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound && !explicit => {
            Ok((None, ConfigFileState::NotFound))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            Err(ConfigError::ExplicitFileNotFound {
                path: path.to_path_buf(),
            })
        }
        Err(source) => Err(ConfigError::ReadFile {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn default_sources() -> BTreeMap<&'static str, Source> {
    let keys = [
        "ollama.base_url",
        "ollama.embedding_model",
        "ollama.chat_model",
        "ollama.probe_timeout_secs",
        "ollama.request_timeout_secs",
        "llm.backend",
        "llm.local_only",
        "llm.claude_command",
        "llm.claude_model",
        "llm.claude_timeout_secs",
        "paths.data_dir",
        "crawl.seed_urls",
        "crawl.allowed_host",
        "crawl.allowed_path_prefix",
        "crawl.max_pages",
        "crawl.max_depth",
        "crawl.request_delay_ms",
        "crawl.user_agent",
        "chunking.target_chars",
        "chunking.max_chars",
        "chunking.min_chars",
        "chunking.overlap_chars",
        "chunking.respect_headings",
        "retrieval.top_k",
        "retrieval.min_score",
    ];
    keys.into_iter().map(|k| (k, Source::Default)).collect()
}

fn apply_opt<T>(
    slot: &mut T,
    sources: &mut BTreeMap<&'static str, Source>,
    key: &'static str,
    value: Option<T>,
    source: Source,
) {
    if let Some(val) = value {
        *slot = val;
        sources.insert(key, source);
    }
}

fn apply_partial(
    config: &mut Config,
    sources: &mut BTreeMap<&'static str, Source>,
    raw_backend: &mut Option<String>,
    partial: PartialConfig,
) {
    if let Some(l) = partial.llm {
        if let Some(backend) = l.backend {
            *raw_backend = Some(backend);
            sources.insert("llm.backend", Source::File);
        }
        apply_opt(
            &mut config.llm.local_only,
            sources,
            "llm.local_only",
            l.local_only,
            Source::File,
        );
        apply_opt(
            &mut config.llm.claude_command,
            sources,
            "llm.claude_command",
            l.claude_command,
            Source::File,
        );
        apply_opt(
            &mut config.llm.claude_model,
            sources,
            "llm.claude_model",
            l.claude_model,
            Source::File,
        );
        apply_opt(
            &mut config.llm.claude_timeout_secs,
            sources,
            "llm.claude_timeout_secs",
            l.claude_timeout_secs,
            Source::File,
        );
    }
    if let Some(o) = partial.ollama {
        apply_opt(
            &mut config.ollama.base_url,
            sources,
            "ollama.base_url",
            o.base_url,
            Source::File,
        );
        apply_opt(
            &mut config.ollama.embedding_model,
            sources,
            "ollama.embedding_model",
            o.embedding_model,
            Source::File,
        );
        apply_opt(
            &mut config.ollama.chat_model,
            sources,
            "ollama.chat_model",
            o.chat_model,
            Source::File,
        );
        apply_opt(
            &mut config.ollama.probe_timeout_secs,
            sources,
            "ollama.probe_timeout_secs",
            o.probe_timeout_secs,
            Source::File,
        );
        apply_opt(
            &mut config.ollama.request_timeout_secs,
            sources,
            "ollama.request_timeout_secs",
            o.request_timeout_secs,
            Source::File,
        );
    }
    if let Some(p) = partial.paths {
        apply_opt(
            &mut config.paths.data_dir,
            sources,
            "paths.data_dir",
            p.data_dir,
            Source::File,
        );
    }
    if let Some(c) = partial.crawl {
        apply_opt(
            &mut config.crawl.seed_urls,
            sources,
            "crawl.seed_urls",
            c.seed_urls,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.allowed_host,
            sources,
            "crawl.allowed_host",
            c.allowed_host,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.allowed_path_prefix,
            sources,
            "crawl.allowed_path_prefix",
            c.allowed_path_prefix,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.max_pages,
            sources,
            "crawl.max_pages",
            c.max_pages,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.max_depth,
            sources,
            "crawl.max_depth",
            c.max_depth,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.request_delay_ms,
            sources,
            "crawl.request_delay_ms",
            c.request_delay_ms,
            Source::File,
        );
        apply_opt(
            &mut config.crawl.user_agent,
            sources,
            "crawl.user_agent",
            c.user_agent,
            Source::File,
        );
    }
    if let Some(ch) = partial.chunking {
        apply_opt(
            &mut config.chunking.target_chars,
            sources,
            "chunking.target_chars",
            ch.target_chars,
            Source::File,
        );
        apply_opt(
            &mut config.chunking.max_chars,
            sources,
            "chunking.max_chars",
            ch.max_chars,
            Source::File,
        );
        apply_opt(
            &mut config.chunking.min_chars,
            sources,
            "chunking.min_chars",
            ch.min_chars,
            Source::File,
        );
        apply_opt(
            &mut config.chunking.overlap_chars,
            sources,
            "chunking.overlap_chars",
            ch.overlap_chars,
            Source::File,
        );
        apply_opt(
            &mut config.chunking.respect_headings,
            sources,
            "chunking.respect_headings",
            ch.respect_headings,
            Source::File,
        );
    }
    if let Some(r) = partial.retrieval {
        apply_opt(
            &mut config.retrieval.top_k,
            sources,
            "retrieval.top_k",
            r.top_k,
            Source::File,
        );
        apply_opt(
            &mut config.retrieval.min_score,
            sources,
            "retrieval.min_score",
            r.min_score,
            Source::File,
        );
    }
}

fn apply_env_var(
    slot: &mut String,
    sources: &mut BTreeMap<&'static str, Source>,
    env: &EnvSnapshot,
    var: &'static str,
    key: &'static str,
) {
    if let Some(val) = env.get(var) {
        *slot = val.to_owned();
        sources.insert(key, Source::Env(var));
    }
}

fn apply_env(
    config: &mut Config,
    sources: &mut BTreeMap<&'static str, Source>,
    raw_backend: &mut Option<String>,
    raw_local_only: &mut Option<String>,
    env: &EnvSnapshot,
) {
    apply_env_var(
        &mut config.ollama.base_url,
        sources,
        env,
        "S247_OLLAMA_URL",
        "ollama.base_url",
    );
    apply_env_var(
        &mut config.ollama.embedding_model,
        sources,
        env,
        "S247_EMBEDDING_MODEL",
        "ollama.embedding_model",
    );
    apply_env_var(
        &mut config.ollama.chat_model,
        sources,
        env,
        "S247_CHAT_MODEL",
        "ollama.chat_model",
    );
    if let Some(val) = env.get("S247_LLM_BACKEND") {
        *raw_backend = Some(val.to_owned());
        sources.insert("llm.backend", Source::Env("S247_LLM_BACKEND"));
    }
    if let Some(val) = env.get("S247_LOCAL_ONLY") {
        *raw_local_only = Some(val.to_owned());
        sources.insert("llm.local_only", Source::Env("S247_LOCAL_ONLY"));
    }
    apply_env_var(
        &mut config.llm.claude_command,
        sources,
        env,
        "S247_CLAUDE_CMD",
        "llm.claude_command",
    );
    apply_env_var(
        &mut config.llm.claude_model,
        sources,
        env,
        "S247_CLAUDE_MODEL",
        "llm.claude_model",
    );
    apply_env_var(
        &mut config.paths.data_dir,
        sources,
        env,
        "S247_DATA_DIR",
        "paths.data_dir",
    );
}

fn apply_cli(
    config: &mut Config,
    sources: &mut BTreeMap<&'static str, Source>,
    raw_backend: &mut Option<String>,
    overrides: &CliConfigOverrides,
) -> Result<(), ConfigError> {
    if let Some(url) = &overrides.ollama_url {
        config.ollama.base_url = url.clone();
        sources.insert("ollama.base_url", Source::Flag("--ollama-url"));
    }
    if let Some(backend) = overrides.backend {
        *raw_backend = Some(backend.as_str().to_owned());
        sources.insert("llm.backend", Source::Flag("--backend"));
    }
    if overrides.local_only {
        config.llm.local_only = true;
        sources.insert("llm.local_only", Source::Flag("--local-only"));
    }
    if let Some(dir) = &overrides.data_dir {
        if dir.trim().is_empty() {
            return Err(ConfigError::InvalidValue {
                key: "paths.data_dir",
                value: dir.clone(),
                origin: "flag --data-dir".to_owned(),
                reason: "must not be empty".to_owned(),
            });
        }
        config.paths.data_dir = dir.clone();
        sources.insert("paths.data_dir", Source::Flag("--data-dir"));
    }
    Ok(())
}

fn source_of(sources: &BTreeMap<&'static str, Source>, key: &'static str) -> Source {
    sources.get(key).copied().unwrap_or(Source::Default)
}

fn validate_model_name(
    raw: &mut String,
    key: &'static str,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
) -> Result<(), ConfigError> {
    let trimmed = raw.trim().to_owned();
    let origin = source_of(sources, key).error_origin(file_path);
    if trimmed.is_empty() {
        return Err(ConfigError::InvalidValue {
            key,
            value: raw.clone(),
            origin,
            reason: "model name must not be empty".to_owned(),
        });
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(ConfigError::InvalidValue {
            key,
            value: raw.clone(),
            origin,
            reason: "model name must not contain whitespace".to_owned(),
        });
    }
    *raw = trimmed;
    Ok(())
}

fn validate_config(
    config: &mut Config,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
    raw_backend: Option<&str>,
    raw_local_only: Option<&str>,
) -> Result<OllamaEndpoint, ConfigError> {
    validate_llm(
        &mut config.llm,
        sources,
        file_path,
        raw_backend,
        raw_local_only,
    )?;
    let url_origin = source_of(sources, "ollama.base_url").error_origin(file_path);
    let endpoint = OllamaEndpoint::parse(&config.ollama.base_url).map_err(|reason| {
        ConfigError::InvalidUrl {
            key: "ollama.base_url",
            value: config.ollama.base_url.clone(),
            origin: url_origin,
            reason,
        }
    })?;
    config.ollama.base_url = endpoint.as_str().to_owned();

    validate_model_name(
        &mut config.ollama.embedding_model,
        "ollama.embedding_model",
        sources,
        file_path,
    )?;
    validate_model_name(
        &mut config.ollama.chat_model,
        "ollama.chat_model",
        sources,
        file_path,
    )?;

    if !(1..=60).contains(&config.ollama.probe_timeout_secs) {
        return Err(ConfigError::InvalidValue {
            key: "ollama.probe_timeout_secs",
            value: config.ollama.probe_timeout_secs.to_string(),
            origin: source_of(sources, "ollama.probe_timeout_secs").error_origin(file_path),
            reason: "must be between 1 and 60".to_owned(),
        });
    }
    if !(1..=3600).contains(&config.ollama.request_timeout_secs) {
        return Err(ConfigError::InvalidValue {
            key: "ollama.request_timeout_secs",
            value: config.ollama.request_timeout_secs.to_string(),
            origin: source_of(sources, "ollama.request_timeout_secs").error_origin(file_path),
            reason: "must be between 1 and 3600".to_owned(),
        });
    }

    validate_crawl(&mut config.crawl, sources, file_path)?;
    validate_chunking(&config.chunking, sources, file_path)?;
    validate_retrieval(&config.retrieval, sources, file_path)?;

    Ok(endpoint)
}

fn validate_llm(
    llm: &mut LlmConfig,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
    raw_backend: Option<&str>,
    raw_local_only: Option<&str>,
) -> Result<(), ConfigError> {
    if let Some(raw) = raw_backend {
        let Some(parsed) = LlmBackend::parse_str(raw) else {
            return Err(ConfigError::InvalidValue {
                key: "llm.backend",
                value: raw.to_owned(),
                origin: source_of(sources, "llm.backend").error_origin(file_path),
                reason: "must be one of: auto, claude, ollama".to_owned(),
            });
        };
        llm.backend = parsed;
    }

    if let Some(raw) = raw_local_only
        && source_of(sources, "llm.local_only") != Source::Flag("--local-only")
    {
        match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => llm.local_only = true,
            "false" | "0" | "no" => llm.local_only = false,
            _ => {
                return Err(ConfigError::InvalidValue {
                    key: "llm.local_only",
                    value: raw.to_owned(),
                    origin: source_of(sources, "llm.local_only").error_origin(file_path),
                    reason: "must be a boolean (true or false)".to_owned(),
                });
            }
        }
    }

    let cmd_trimmed = llm.claude_command.trim().to_owned();
    if cmd_trimmed.is_empty() {
        return Err(ConfigError::InvalidValue {
            key: "llm.claude_command",
            value: llm.claude_command.clone(),
            origin: source_of(sources, "llm.claude_command").error_origin(file_path),
            reason: "must not be empty".to_owned(),
        });
    }
    llm.claude_command = cmd_trimmed;

    let model_trimmed = llm.claude_model.trim().to_owned();
    if model_trimmed.chars().any(char::is_whitespace) {
        return Err(ConfigError::InvalidValue {
            key: "llm.claude_model",
            value: llm.claude_model.clone(),
            origin: source_of(sources, "llm.claude_model").error_origin(file_path),
            reason: "model name must not contain whitespace".to_owned(),
        });
    }
    llm.claude_model = model_trimmed;

    if !(1..=3600).contains(&llm.claude_timeout_secs) {
        return Err(ConfigError::InvalidValue {
            key: "llm.claude_timeout_secs",
            value: llm.claude_timeout_secs.to_string(),
            origin: source_of(sources, "llm.claude_timeout_secs").error_origin(file_path),
            reason: "must be between 1 and 3600".to_owned(),
        });
    }
    Ok(())
}

fn validate_crawl(
    crawl: &mut CrawlConfig,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
) -> Result<(), ConfigError> {
    if crawl.seed_urls.is_empty() {
        return Err(ConfigError::InvalidValue {
            key: "crawl.seed_urls",
            value: "[]".to_owned(),
            origin: source_of(sources, "crawl.seed_urls").error_origin(file_path),
            reason: "must contain at least one URL".to_owned(),
        });
    }
    for url in &crawl.seed_urls {
        let valid = reqwest::Url::parse(url)
            .ok()
            .is_some_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
        if !valid {
            return Err(ConfigError::InvalidValue {
                key: "crawl.seed_urls",
                value: url.clone(),
                origin: source_of(sources, "crawl.seed_urls").error_origin(file_path),
                reason: "each seed URL must be a valid http or https URL".to_owned(),
            });
        }
    }

    let host_trimmed = crawl.allowed_host.trim().to_owned();
    if host_trimmed.is_empty() || host_trimmed.chars().any(char::is_whitespace) {
        return Err(ConfigError::InvalidValue {
            key: "crawl.allowed_host",
            value: crawl.allowed_host.clone(),
            origin: source_of(sources, "crawl.allowed_host").error_origin(file_path),
            reason: "must be a non-empty hostname without whitespace".to_owned(),
        });
    }
    crawl.allowed_host = host_trimmed;

    if !crawl.allowed_path_prefix.starts_with('/') {
        return Err(ConfigError::InvalidValue {
            key: "crawl.allowed_path_prefix",
            value: crawl.allowed_path_prefix.clone(),
            origin: source_of(sources, "crawl.allowed_path_prefix").error_origin(file_path),
            reason: "must start with '/'".to_owned(),
        });
    }

    if crawl.max_pages < 1 {
        return Err(ConfigError::InvalidValue {
            key: "crawl.max_pages",
            value: crawl.max_pages.to_string(),
            origin: source_of(sources, "crawl.max_pages").error_origin(file_path),
            reason: "must be >= 1".to_owned(),
        });
    }
    if crawl.request_delay_ms < 100 {
        return Err(ConfigError::InvalidValue {
            key: "crawl.request_delay_ms",
            value: crawl.request_delay_ms.to_string(),
            origin: source_of(sources, "crawl.request_delay_ms").error_origin(file_path),
            reason: "must be >= 100".to_owned(),
        });
    }

    let ua_trimmed = crawl.user_agent.trim().to_owned();
    if ua_trimmed.is_empty() {
        return Err(ConfigError::InvalidValue {
            key: "crawl.user_agent",
            value: crawl.user_agent.clone(),
            origin: source_of(sources, "crawl.user_agent").error_origin(file_path),
            reason: "must not be empty".to_owned(),
        });
    }
    crawl.user_agent = ua_trimmed;
    Ok(())
}

fn validate_chunking(
    chunking: &ChunkingConfig,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
) -> Result<(), ConfigError> {
    if chunking.min_chars > chunking.target_chars {
        return Err(ConfigError::InvalidValue {
            key: "chunking.min_chars",
            value: chunking.min_chars.to_string(),
            origin: source_of(sources, "chunking.min_chars").error_origin(file_path),
            reason: format!(
                "must be <= chunking.target_chars ({})",
                chunking.target_chars
            ),
        });
    }
    if chunking.target_chars > chunking.max_chars {
        return Err(ConfigError::InvalidValue {
            key: "chunking.target_chars",
            value: chunking.target_chars.to_string(),
            origin: source_of(sources, "chunking.target_chars").error_origin(file_path),
            reason: format!("must be <= chunking.max_chars ({})", chunking.max_chars),
        });
    }
    if chunking.overlap_chars >= chunking.min_chars {
        return Err(ConfigError::InvalidValue {
            key: "chunking.overlap_chars",
            value: chunking.overlap_chars.to_string(),
            origin: source_of(sources, "chunking.overlap_chars").error_origin(file_path),
            reason: format!("must be < chunking.min_chars ({})", chunking.min_chars),
        });
    }
    Ok(())
}

fn validate_retrieval(
    retrieval: &RetrievalConfig,
    sources: &BTreeMap<&'static str, Source>,
    file_path: &Path,
) -> Result<(), ConfigError> {
    if !(1..=50).contains(&retrieval.top_k) {
        return Err(ConfigError::InvalidValue {
            key: "retrieval.top_k",
            value: retrieval.top_k.to_string(),
            origin: source_of(sources, "retrieval.top_k").error_origin(file_path),
            reason: "must be between 1 and 50".to_owned(),
        });
    }
    if !retrieval.min_score.is_finite() || !(-1.0..=1.0).contains(&retrieval.min_score) {
        return Err(ConfigError::InvalidValue {
            key: "retrieval.min_score",
            value: retrieval.min_score.to_string(),
            origin: source_of(sources, "retrieval.min_score").error_origin(file_path),
            reason: "must be a finite number between -1.0 and 1.0".to_owned(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{CliConfigOverrides, ConfigError, ConfigFileState, Source, load_with};
    use crate::env::EnvSnapshot;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn missing_default_config_uses_defaults() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        let data_dir = tmp.path().join("data");
        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", data_dir.to_str().expect("utf8")),
        ]);

        let report =
            load_with(&CliConfigOverrides::default(), &env, None, tmp.path()).expect("load");
        assert_eq!(report.config_file.state, ConfigFileState::NotFound);
        assert_eq!(report.config.ollama.base_url, "http://127.0.0.1:11434");
        assert_eq!(report.config.ollama.chat_model, "llama3.2");
        assert_eq!(report.sources["ollama.base_url"], Source::Default);
        assert_eq!(
            report.sources["paths.data_dir"],
            Source::Env("S247_DATA_DIR")
        );
    }

    #[test]
    fn layering_precedence_defaults_lt_file_lt_env_lt_flag() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        fs::create_dir_all(&cfg_dir).expect("mkdir");
        fs::write(
            cfg_dir.join("config.toml"),
            r#"
[ollama]
base_url = "http://localhost:11434"
chat_model = "from-file"

[retrieval]
top_k = 10
"#,
        )
        .expect("write config");

        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            (
                "S247_DATA_DIR",
                tmp.path().join("env_data").to_str().expect("utf8"),
            ),
            ("S247_OLLAMA_URL", "http://[::1]:11434"),
            ("S247_CHAT_MODEL", "qwen3.5:4b"),
        ]);
        let overrides = CliConfigOverrides {
            config_path: None,
            data_dir: Some(tmp.path().join("flag_data").to_string_lossy().into_owned()),
            ollama_url: Some("http://LOCALHOST:11434/".to_owned()),
            ..CliConfigOverrides::default()
        };

        let report = load_with(&overrides, &env, None, tmp.path()).expect("load");
        assert_eq!(report.config_file.state, ConfigFileState::Loaded);
        assert_eq!(report.config.ollama.base_url, "http://localhost:11434");
        assert_eq!(
            report.sources["ollama.base_url"],
            Source::Flag("--ollama-url")
        );
        assert_eq!(report.config.ollama.chat_model, "qwen3.5:4b");
        assert_eq!(
            report.sources["ollama.chat_model"],
            Source::Env("S247_CHAT_MODEL")
        );
        assert_eq!(report.config.retrieval.top_k, 10);
        assert_eq!(report.sources["retrieval.top_k"], Source::File);
        assert_eq!(report.sources["paths.data_dir"], Source::Flag("--data-dir"));
        assert_eq!(report.sources["chunking.target_chars"], Source::Default);
    }

    #[test]
    fn empty_env_var_counts_as_unset_and_preserves_file_value() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        fs::create_dir_all(&cfg_dir).expect("mkdir");
        fs::write(
            cfg_dir.join("config.toml"),
            r#"
[ollama]
chat_model = "from-file"
"#,
        )
        .expect("write config");

        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            (
                "S247_DATA_DIR",
                tmp.path().join("data").to_str().expect("utf8"),
            ),
            ("S247_CHAT_MODEL", ""),
        ]);

        let report =
            load_with(&CliConfigOverrides::default(), &env, None, tmp.path()).expect("load");
        assert_eq!(report.config.ollama.chat_model, "from-file");
        assert_eq!(report.sources["ollama.chat_model"], Source::File);
    }

    #[test]
    fn missing_explicit_config_file_fails_naming_file() {
        let tmp = tempdir().expect("tempdir");
        let missing = tmp.path().join("missing.toml");
        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", tmp.path().to_str().expect("utf8")),
            ("S247_DATA_DIR", tmp.path().to_str().expect("utf8")),
        ]);
        let overrides = CliConfigOverrides {
            config_path: Some(missing.clone()),
            ..CliConfigOverrides::default()
        };

        let err = load_with(&overrides, &env, None, tmp.path()).expect_err("must fail");
        assert!(matches!(err, ConfigError::ExplicitFileNotFound { .. }));
        assert!(err.to_string().contains("--config"));
        assert!(err.to_string().contains("missing.toml"));
    }

    #[test]
    fn deny_unknown_fields_rejects_unknown_keys_at_root_and_section() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        fs::create_dir_all(&cfg_dir).expect("mkdir");
        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", tmp.path().to_str().expect("utf8")),
        ]);

        fs::write(cfg_dir.join("config.toml"), "[unknown_section]\na = 1\n").expect("write");
        let err = load_with(&CliConfigOverrides::default(), &env, None, tmp.path())
            .expect_err("unknown section");
        assert!(matches!(err, ConfigError::ParseFile { .. }));
        assert!(err.to_string().contains("unknown_section"));

        fs::write(cfg_dir.join("config.toml"), "[ollama]\nunknown_key = 1\n").expect("write");
        let err2 = load_with(&CliConfigOverrides::default(), &env, None, tmp.path())
            .expect_err("unknown field");
        assert!(matches!(err2, ConfigError::ParseFile { .. }));
        assert!(err2.to_string().contains("unknown_key"));
    }

    #[test]
    fn validation_rules_reject_invalid_values_naming_key_and_origin() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        fs::create_dir_all(&cfg_dir).expect("mkdir");
        let base_env = [
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", tmp.path().to_str().expect("utf8")),
        ];

        let bad_tomls = [
            (
                "[ollama]\nprobe_timeout_secs = 0\n",
                "ollama.probe_timeout_secs",
            ),
            (
                "[ollama]\nprobe_timeout_secs = 61\n",
                "ollama.probe_timeout_secs",
            ),
            (
                "[ollama]\nrequest_timeout_secs = 0\n",
                "ollama.request_timeout_secs",
            ),
            (
                "[ollama]\nrequest_timeout_secs = 3601\n",
                "ollama.request_timeout_secs",
            ),
            (
                "[ollama]\nchat_model = \"bad model\"\n",
                "ollama.chat_model",
            ),
            (
                "[ollama]\nembedding_model = \"   \"\n",
                "ollama.embedding_model",
            ),
            ("[crawl]\nmax_pages = 0\n", "crawl.max_pages"),
            ("[crawl]\nrequest_delay_ms = 99\n", "crawl.request_delay_ms"),
            (
                "[crawl]\nallowed_path_prefix = \"help/\"\n",
                "crawl.allowed_path_prefix",
            ),
            ("[crawl]\nseed_urls = []\n", "crawl.seed_urls"),
            ("[chunking]\nmin_chars = 1600\n", "chunking.min_chars"),
            ("[chunking]\ntarget_chars = 2500\n", "chunking.target_chars"),
            (
                "[chunking]\noverlap_chars = 250\n",
                "chunking.overlap_chars",
            ),
            ("[retrieval]\ntop_k = 0\n", "retrieval.top_k"),
            ("[retrieval]\ntop_k = 51\n", "retrieval.top_k"),
            ("[retrieval]\nmin_score = 1.5\n", "retrieval.min_score"),
            ("[retrieval]\nmin_score = nan\n", "retrieval.min_score"),
        ];

        let env = EnvSnapshot::from_pairs(base_env);
        for (toml_str, expected_key) in bad_tomls {
            fs::write(cfg_dir.join("config.toml"), toml_str).expect("write");
            let err = load_with(&CliConfigOverrides::default(), &env, None, tmp.path())
                .expect_err(&format!("expected failure for {expected_key}"));
            let msg = err.to_string();
            assert!(
                msg.contains(expected_key),
                "msg={msg} expected {expected_key}"
            );
            assert!(
                msg.contains("config.toml"),
                "msg={msg} should name config file"
            );
        }

        fs::remove_file(cfg_dir.join("config.toml")).expect("rm");
        let env_bad_url = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", tmp.path().to_str().expect("utf8")),
            ("S247_OLLAMA_URL", "http://192.168.1.3:11434"),
        ]);
        let url_err = load_with(
            &CliConfigOverrides::default(),
            &env_bad_url,
            None,
            tmp.path(),
        )
        .expect_err("non-loopback env");
        let msg = url_err.to_string();
        assert!(msg.contains("ollama.base_url"));
        assert!(msg.contains("S247_OLLAMA_URL"));
    }
}
