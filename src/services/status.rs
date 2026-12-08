use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::config::{ConfigFileInfo, ConfigFileState, ConfigReport, LlmBackend};
use crate::env::EnvSnapshot;
use crate::llm::claude::{ClaudeCliClient, ClaudeCliConfig};
use crate::ollama::{
    DEFAULT_OLLAMA_URL, ModelInfo, OllamaClient, OllamaError, Timeouts, has_model,
};
use crate::services::runtime;
use crate::storage::{documents, embeddings, runs};

/// Operational status of an individual component in `s247 status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ComponentState {
    Operational,
    Available,
    Configured,
    Unavailable,
    NotImplemented,
}

impl fmt::Display for ComponentState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Operational => "OPERATIONAL",
            Self::Available => "AVAILABLE",
            Self::Configured => "CONFIGURED",
            Self::Unavailable => "UNAVAILABLE",
            Self::NotImplemented => "NOT_IMPLEMENTED",
        };
        f.pad(label)
    }
}

/// Host OS family used to tailor setup instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    MacOs,
    Linux,
    Other,
}

impl Os {
    /// Detects the host OS family from `std::env::consts::OS`.
    pub fn current() -> Self {
        Self::from_const(std::env::consts::OS)
    }

    pub fn from_const(os_name: &str) -> Self {
        match os_name {
            "macos" => Self::MacOs,
            "linux" => Self::Linux,
            _ => Self::Other,
        }
    }
}

/// Role of a configured Ollama model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    Embedding,
    Chat,
}

/// A configured model missing from the probed Ollama server (or unverified because unreachable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingModel<'a> {
    pub role: ModelRole,
    pub name: &'a str,
}

/// Outcome of probing the configured Ollama endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OllamaProbe {
    Reachable {
        version: String,
        models: Vec<ModelInfo>,
    },
    Unreachable {
        reason: String,
    },
    Invalid {
        reason: String,
    },
}

/// Platform info serialized in `StatusReport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatformInfo {
    pub os: String,
    pub arch: String,
}

/// Data directory check result serialized in `StatusReport`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DataDirStatus {
    pub path: PathBuf,
    pub state: ComponentState,
    #[serde(skip)]
    pub detail: String,
}

/// Single row in the status component breakdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusComponent {
    pub id: &'static str,
    pub label: &'static str,
    pub state: ComponentState,
    pub detail: String,
    pub milestone: Option<String>,
}

/// Document counts by lifecycle status in [`KnowledgeBase`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentCounts {
    pub active: u64,
    pub missing: u64,
    pub disallowed: u64,
}

/// Summary of the most recent crawl run in [`KnowledgeBase`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastRunInfo {
    pub id: i64,
    pub status: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub visited: u64,
}

/// Read-only summary of the SQLite knowledge base and embedding index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeBase {
    pub documents: DocumentCounts,
    pub chunks: u64,
    pub embedded_current: u64,
    pub embedding_model: String,
    pub last_run: Option<LastRunInfo>,
}

enum KnowledgeBaseProbe {
    NotCreated,
    Ready(KnowledgeBase),
    Error(String),
}

/// Full status report for `s247 status` (human and JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusReport {
    pub version: String,
    pub platform: PlatformInfo,
    pub config_file: ConfigFileInfo,
    pub data_dir: DataDirStatus,
    pub knowledge_base: Option<KnowledgeBase>,
    pub components: Vec<StatusComponent>,
    pub setup_steps: Vec<String>,
    pub ready: bool,
    pub llm_backend: LlmBackend,
    pub local_only: bool,
    pub claude_available: bool,
    pub retrieval_mode: &'static str,
}

/// Probes Ollama (using current process environment for Claude CLI lookup) and constructs `StatusReport`.
pub fn collect_status(config_report: &ConfigReport) -> StatusReport {
    let env = EnvSnapshot::capture();
    collect_status_with_env(config_report, &env)
}

/// Probes Ollama and Claude CLI availability and constructs the full read-only `StatusReport`.
pub fn collect_status_with_env(config_report: &ConfigReport, env: &EnvSnapshot) -> StatusReport {
    let timeouts = Timeouts {
        probe: Duration::from_secs(config_report.config.ollama.probe_timeout_secs),
        request: Duration::from_secs(config_report.config.ollama.request_timeout_secs),
    };
    let probe = match OllamaClient::new(&config_report.endpoint, timeouts) {
        Ok(client) => probe_ollama(&client),
        Err(err) => OllamaProbe::Unreachable {
            reason: err.to_string(),
        },
    };
    let effective_backend = config_report.config.effective_llm_backend();
    let claude_available =
        if config_report.config.llm.local_only || effective_backend == LlmBackend::Ollama {
            false
        } else {
            ClaudeCliClient::discover(
                ClaudeCliConfig {
                    command: config_report.config.llm.claude_command.clone(),
                    model: config_report.config.llm.claude_model.clone(),
                    timeout: Duration::from_secs(config_report.config.llm.claude_timeout_secs),
                },
                env,
            )
            .is_available()
        };
    build_report_with_claude(config_report, Os::current(), &probe, claude_available)
}

/// Probes `/api/version` and `/api/tags` on an `OllamaClient`.
pub fn probe_ollama(client: &OllamaClient) -> OllamaProbe {
    let version = match client.version() {
        Ok(info) => info.version,
        Err(err) => return probe_from_error(err),
    };
    match client.list_models() {
        Ok(models) => OllamaProbe::Reachable { version, models },
        Err(err) => probe_from_error(err),
    }
}

fn probe_from_error(err: OllamaError) -> OllamaProbe {
    match err {
        OllamaError::Unreachable(reason) => OllamaProbe::Unreachable {
            reason: format!("not reachable ({reason})"),
        },
        OllamaError::ClientBuild(reason) => OllamaProbe::Unreachable { reason },
        OllamaError::Endpoint(reason) => OllamaProbe::Invalid {
            reason: reason.to_string(),
        },
        OllamaError::Http { status } => OllamaProbe::Invalid {
            reason: format!("HTTP {status}"),
        },
        OllamaError::Redirect { status } => OllamaProbe::Invalid {
            reason: format!("unexpected redirect (HTTP {status}), not followed"),
        },
        OllamaError::InvalidResponse(reason) => OllamaProbe::Invalid { reason },
        OllamaError::Server(msg) => OllamaProbe::Invalid {
            reason: format!("Ollama reported an error: {msg}"),
        },
        OllamaError::Output(err) => OllamaProbe::Invalid {
            reason: format!("failed to write streamed output: {err}"),
        },
    }
}

/// Builds a `StatusReport` from config, OS, and a precomputed `OllamaProbe` (assuming Claude CLI unavailable).
pub fn build_report(config_report: &ConfigReport, os: Os, probe: &OllamaProbe) -> StatusReport {
    build_report_with_claude(config_report, os, probe, false)
}

/// Builds a `StatusReport` from config, OS, `OllamaProbe`, and Claude CLI availability.
pub fn build_report_with_claude(
    config_report: &ConfigReport,
    os: Os,
    probe: &OllamaProbe,
    claude_available: bool,
) -> StatusReport {
    let version = env!("CARGO_PKG_VERSION").to_owned();
    let data_dir = inspect_data_dir(&config_report.paths.data_dir);
    let url = config_report.endpoint.as_str();
    let embedding_name = &config_report.config.ollama.embedding_model;
    let chat_name = &config_report.config.ollama.chat_model;
    let db_path = &config_report.paths.db_path;
    let kb_probe = inspect_knowledge_base(config_report, embedding_name);

    let config_detail = match config_report.config_file.state {
        ConfigFileState::NotFound => "defaults".to_owned(),
        ConfigFileState::Loaded | ConfigFileState::LoadedExplicit => {
            config_report.config_file.path.display().to_string()
        }
    };

    let (ollama_state, ollama_detail) = match probe {
        OllamaProbe::Reachable { version, .. } => (
            ComponentState::Available,
            format!("{url} (version {version})"),
        ),
        OllamaProbe::Unreachable { reason } | OllamaProbe::Invalid { reason } => {
            (ComponentState::Unavailable, format!("{url}: {reason}"))
        }
    };

    let (embed_state, embed_detail, embed_missing) = model_component(probe, embedding_name);
    let (chat_state, chat_detail, chat_missing) = model_component(probe, chat_name);

    let mut missing = Vec::new();
    if embed_missing {
        missing.push(MissingModel {
            role: ModelRole::Embedding,
            name: embedding_name.as_str(),
        });
    }
    if chat_missing {
        missing.push(MissingModel {
            role: ModelRole::Chat,
            name: chat_name.as_str(),
        });
    }

    let (db_state, db_detail) = match &kb_probe {
        KnowledgeBaseProbe::NotCreated => (
            ComponentState::Configured,
            format!("{} (not created yet)", db_path.display()),
        ),
        KnowledgeBaseProbe::Ready(kb) => {
            let state = if kb.documents.active == 0 {
                ComponentState::Configured
            } else {
                ComponentState::Operational
            };
            let detail = format!(
                "{}: {} active documents, {} chunks",
                db_path.display(),
                kb.documents.active,
                kb.chunks
            );
            (state, detail)
        }
        KnowledgeBaseProbe::Error(err) => (
            ComponentState::Unavailable,
            format!("{}: {err}", db_path.display()),
        ),
    };

    let (update_state, update_detail) = match &kb_probe {
        KnowledgeBaseProbe::NotCreated => (ComponentState::Operational, "never run".to_owned()),
        KnowledgeBaseProbe::Ready(kb) => {
            let detail = match &kb.last_run {
                Some(run) => {
                    let ts = run.finished_at.as_deref().unwrap_or(&run.started_at);
                    format!(
                        "last run #{} {} at {ts}, {} pages",
                        run.id, run.status, run.visited
                    )
                }
                None => "never run".to_owned(),
            };
            (ComponentState::Operational, detail)
        }
        KnowledgeBaseProbe::Error(_) => (
            ComponentState::Unavailable,
            "database unavailable".to_owned(),
        ),
    };

    let (active_docs, active_chunks, embedded_current, db_errored) = match &kb_probe {
        KnowledgeBaseProbe::NotCreated => (0, 0, 0, false),
        KnowledgeBaseProbe::Ready(kb) => {
            (kb.documents.active, kb.chunks, kb.embedded_current, false)
        }
        KnowledgeBaseProbe::Error(_) => (0, 0, 0, true),
    };

    let effective_backend = config_report.config.effective_llm_backend();
    let local_only = config_report.config.llm.local_only;

    let (claude_state, claude_detail) = if local_only {
        (
            ComponentState::Configured,
            "disabled (--local-only)".to_owned(),
        )
    } else if effective_backend == LlmBackend::Ollama {
        (
            ComponentState::Configured,
            "disabled (llm.backend = ollama)".to_owned(),
        )
    } else if claude_available {
        (
            ComponentState::Available,
            format!(
                "{} (primary in {} mode)",
                config_report.config.llm.claude_command,
                effective_backend.as_str()
            ),
        )
    } else {
        (
            ComponentState::Unavailable,
            format!(
                "{} not found (falling back to Ollama)",
                config_report.config.llm.claude_command
            ),
        )
    };

    let (search_state, search_detail, retrieval_mode) = if embed_state == ComponentState::Available
        && !db_errored
        && active_chunks > 0
        && embedded_current > 0
    {
        if embedded_current < active_chunks {
            (
                ComponentState::Available,
                format!(
                    "{embedded_current}/{active_chunks} chunks embedded; run `s247 index` to finish"
                ),
                "semantic",
            )
        } else {
            (
                ComponentState::Operational,
                format!("{active_chunks}/{active_chunks} chunks embedded with {embedding_name}"),
                "semantic",
            )
        }
    } else if db_errored {
        (
            ComponentState::Unavailable,
            "database unavailable".to_owned(),
            "unavailable",
        )
    } else if active_chunks > 0 && embed_state != ComponentState::Available {
        (
            ComponentState::Available,
            "SQLite FTS5 keyword fallback (Ollama embedding unavailable)".to_owned(),
            "fts5",
        )
    } else if embed_state != ComponentState::Available {
        (
            ComponentState::Unavailable,
            "needs the embedding model".to_owned(),
            "unavailable",
        )
    } else {
        (
            ComponentState::Configured,
            "nothing indexed yet".to_owned(),
            "fts5",
        )
    };

    let (answers_state, answers_detail) = if claude_available
        && !local_only
        && effective_backend != LlmBackend::Ollama
        && !db_errored
        && active_docs > 0
    {
        if chat_state == ComponentState::Available {
            (
                ComponentState::Operational,
                "Claude CLI primary, Local Ollama fallback".to_owned(),
            )
        } else {
            (
                ComponentState::Operational,
                format!("Claude CLI ({retrieval_mode} retrieval)"),
            )
        }
    } else if claude_available && !local_only && effective_backend != LlmBackend::Ollama {
        (ComponentState::Unavailable, "needs an index".to_owned())
    } else if matches!(
        search_state,
        ComponentState::Operational | ComponentState::Available
    ) && chat_state == ComponentState::Available
        && embedded_current > 0
    {
        (ComponentState::Operational, String::new())
    } else if chat_state != ComponentState::Available {
        (
            ComponentState::Unavailable,
            format!("needs the chat model {chat_name}"),
        )
    } else {
        (ComponentState::Unavailable, "needs an index".to_owned())
    };

    let mut setup_steps =
        if claude_available && !local_only && effective_backend != LlmBackend::Ollama {
            Vec::new()
        } else {
            setup_steps(os, probe, &missing, url)
        };
    if db_errored {
        setup_steps.push(format!(
            "Check or remove the unreadable database at {}",
            db_path.display()
        ));
    } else {
        if active_docs == 0 {
            setup_steps.push("Download the docs: s247 update".to_owned());
        }
        if (active_chunks == 0 || embedded_current < active_chunks)
            && !(claude_available && !local_only && effective_backend == LlmBackend::Claude)
        {
            setup_steps.push("Build the search index: s247 index".to_owned());
        }
    }

    let ollama_ready = ollama_state == ComponentState::Available
        && embed_state == ComponentState::Available
        && chat_state == ComponentState::Available
        && active_docs > 0
        && embedded_current > 0;
    let claude_ready = claude_available
        && !local_only
        && effective_backend != LlmBackend::Ollama
        && active_docs > 0;
    let ready = match effective_backend {
        LlmBackend::Ollama => ollama_ready,
        LlmBackend::Claude => claude_ready,
        LlmBackend::Auto => ollama_ready || claude_ready,
    };

    let knowledge_base = match kb_probe {
        KnowledgeBaseProbe::Ready(kb) => Some(kb),
        KnowledgeBaseProbe::NotCreated | KnowledgeBaseProbe::Error(_) => None,
    };

    let components = vec![
        StatusComponent {
            id: "cli",
            label: "CLI",
            state: ComponentState::Operational,
            detail: String::new(),
            milestone: None,
        },
        StatusComponent {
            id: "config",
            label: "Configuration",
            state: ComponentState::Operational,
            detail: config_detail,
            milestone: None,
        },
        StatusComponent {
            id: "data_dir",
            label: "Data directory",
            state: data_dir.state,
            detail: data_dir.detail.clone(),
            milestone: None,
        },
        StatusComponent {
            id: "database",
            label: "Knowledge base",
            state: db_state,
            detail: db_detail,
            milestone: None,
        },
        StatusComponent {
            id: "update",
            label: "Documentation update",
            state: update_state,
            detail: update_detail,
            milestone: None,
        },
        StatusComponent {
            id: "ollama",
            label: "Ollama server",
            state: ollama_state,
            detail: ollama_detail,
            milestone: None,
        },
        StatusComponent {
            id: "embedding_model",
            label: "Embedding model",
            state: embed_state,
            detail: embed_detail,
            milestone: None,
        },
        StatusComponent {
            id: "chat_model",
            label: "Chat model",
            state: chat_state,
            detail: chat_detail,
            milestone: None,
        },
        StatusComponent {
            id: "search",
            label: "Index and search",
            state: search_state,
            detail: search_detail,
            milestone: None,
        },
        StatusComponent {
            id: "answers",
            label: "Ask, explain, chat",
            state: answers_state,
            detail: answers_detail,
            milestone: None,
        },
        StatusComponent {
            id: "claude_cli",
            label: "Claude CLI",
            state: claude_state,
            detail: claude_detail,
            milestone: None,
        },
    ];

    StatusReport {
        version,
        platform: PlatformInfo {
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
        },
        config_file: config_report.config_file.clone(),
        data_dir,
        knowledge_base,
        components,
        setup_steps,
        ready,
        llm_backend: effective_backend,
        local_only,
        claude_available,
        retrieval_mode,
    }
}

fn inspect_knowledge_base(
    config_report: &ConfigReport,
    embedding_model: &str,
) -> KnowledgeBaseProbe {
    let conn = match runtime::open_read(config_report) {
        Ok(Some(conn)) => conn,
        Ok(None) => return KnowledgeBaseProbe::NotCreated,
        Err(err) => return KnowledgeBaseProbe::Error(err.to_string()),
    };

    let counts = match documents::status_counts(&conn) {
        Ok(counts) => counts,
        Err(err) => return KnowledgeBaseProbe::Error(err.to_string()),
    };
    let last_run = match runs::latest_run(&conn) {
        Ok(run) => run.map(|r| LastRunInfo {
            id: r.id,
            status: r.status.as_str().to_owned(),
            started_at: r.started_at,
            finished_at: r.finished_at,
            visited: r.counters.visited,
        }),
        Err(err) => return KnowledgeBaseProbe::Error(err.to_string()),
    };
    let cov = match embeddings::coverage(&conn, embedding_model, None) {
        Ok(cov) => cov,
        Err(err) => return KnowledgeBaseProbe::Error(err.to_string()),
    };

    KnowledgeBaseProbe::Ready(KnowledgeBase {
        documents: DocumentCounts {
            active: counts.active,
            missing: counts.missing,
            disallowed: counts.disallowed,
        },
        chunks: counts.active_chunks,
        embedded_current: cov.current,
        embedding_model: embedding_model.to_owned(),
        last_run,
    })
}

fn model_component(probe: &OllamaProbe, configured_name: &str) -> (ComponentState, String, bool) {
    match probe {
        OllamaProbe::Reachable { models, .. } => {
            if has_model(models, configured_name) {
                (ComponentState::Available, configured_name.to_owned(), false)
            } else {
                (
                    ComponentState::Unavailable,
                    format!("{configured_name} not installed"),
                    true,
                )
            }
        }
        OllamaProbe::Unreachable { .. } | OllamaProbe::Invalid { .. } => (
            ComponentState::Unavailable,
            format!("{configured_name}: Ollama not reachable"),
            true,
        ),
    }
}

/// Computes OS-specific numbered setup steps from the Ollama probe and missing models.
pub fn setup_steps(
    os: Os,
    ollama: &OllamaProbe,
    missing_models: &[MissingModel<'_>],
    url: &str,
) -> Vec<String> {
    match ollama {
        OllamaProbe::Invalid { reason } => vec![format!(
            "Something answered at {url} but it is not a working Ollama server ({reason}). Check that Ollama is running, or set S247_OLLAMA_URL."
        )],
        OllamaProbe::Unreachable { .. } => {
            let mut steps = match os {
                Os::MacOs => vec![
                    "Install Ollama: brew install ollama, or download the app from https://ollama.com/download/mac".to_owned(),
                    "Start Ollama: open the Ollama app, or run: ollama serve".to_owned(),
                ],
                Os::Linux => vec![
                    "Install Ollama: see https://ollama.com/download/linux".to_owned(),
                    "Start Ollama: ollama serve".to_owned(),
                ],
                Os::Other => vec![
                    "Install Ollama: see https://ollama.com/download".to_owned(),
                    "Start Ollama: ollama serve".to_owned(),
                ],
            };
            append_pull_steps(&mut steps, missing_models);
            if url != DEFAULT_OLLAMA_URL {
                steps.push(format!(
                    "S247 is configured to use {url}. Make sure Ollama listens there."
                ));
            }
            steps
        }
        OllamaProbe::Reachable { .. } => {
            let mut steps = Vec::new();
            append_pull_steps(&mut steps, missing_models);
            steps
        }
    }
}

fn append_pull_steps(steps: &mut Vec<String>, missing_models: &[MissingModel<'_>]) {
    if missing_models.len() == 2 && missing_models[0].name == missing_models[1].name {
        steps.push(format!(
            "Download the embedding and chat model: ollama pull {}",
            missing_models[0].name
        ));
        return;
    }
    for model in missing_models {
        let step = match model.role {
            ModelRole::Embedding => {
                format!("Download the embedding model: ollama pull {}", model.name)
            }
            ModelRole::Chat => format!("Download the chat model: ollama pull {}", model.name),
        };
        steps.push(step);
    }
}

/// Checks `data_dir` without creating any directories or files.
fn inspect_data_dir(path: &Path) -> DataDirStatus {
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => DataDirStatus {
            path: path.to_path_buf(),
            state: ComponentState::Configured,
            detail: "will be created by `s247 update`".to_owned(),
        },
        Err(err) => DataDirStatus {
            path: path.to_path_buf(),
            state: ComponentState::Unavailable,
            detail: err.to_string(),
        },
        Ok(_) => match std::fs::metadata(path) {
            Ok(meta) if meta.is_dir() => DataDirStatus {
                path: path.to_path_buf(),
                state: ComponentState::Available,
                detail: path.display().to_string(),
            },
            Ok(_) => DataDirStatus {
                path: path.to_path_buf(),
                state: ComponentState::Unavailable,
                detail: "exists but is not a directory".to_owned(),
            },
            Err(err) => DataDirStatus {
                path: path.to_path_buf(),
                state: ComponentState::Unavailable,
                detail: err.to_string(),
            },
        },
    }
}

impl StatusReport {
    /// Renders the human-readable `s247 status` output without ANSI colors.
    pub fn render_human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "S247 status (v{}, {} {})\n",
            self.version, self.platform.os, self.platform.arch
        );

        let cfg_state_text = match self.config_file.state {
            ConfigFileState::NotFound => "not found, using defaults",
            ConfigFileState::Loaded => "loaded",
            ConfigFileState::LoadedExplicit => "loaded via --config",
        };
        let _ = writeln!(
            out,
            "Config file     {} ({cfg_state_text})",
            self.config_file.path.display()
        );

        let data_state_text = match self.data_dir.state {
            ComponentState::Available => "AVAILABLE".to_owned(),
            _ => format!("{}: {}", self.data_dir.state, self.data_dir.detail),
        };
        let _ = writeln!(
            out,
            "Data directory  {} ({data_state_text})\n",
            self.data_dir.path.display()
        );

        let _ = writeln!(out, "{:<22}{:<17}Details", "Component", "State");
        for comp in &self.components {
            if comp.detail.is_empty() {
                let _ = writeln!(out, "{:<22}{}", comp.label, comp.state);
            } else {
                let _ = writeln!(out, "{:<22}{:<17}{}", comp.label, comp.state, comp.detail);
            }
        }

        if !self.setup_steps.is_empty() {
            let _ = writeln!(out, "\nSetup needed:");
            for (idx, step) in self.setup_steps.iter().enumerate() {
                let _ = writeln!(out, "  {}. {step}", idx + 1);
            }
        }

        if self.ready {
            let ollama_ok = self
                .components
                .iter()
                .find(|c| c.id == "chat_model")
                .is_some_and(|c| c.state == ComponentState::Available)
                && self
                    .components
                    .iter()
                    .find(|c| c.id == "embedding_model")
                    .is_some_and(|c| c.state == ComponentState::Available)
                && self
                    .knowledge_base
                    .as_ref()
                    .is_some_and(|kb| kb.embedded_current > 0);
            if self.local_only || !self.claude_available || self.llm_backend == LlmBackend::Ollama {
                let _ = writeln!(out, "\nReady: yes. Local AI is available.");
            } else if ollama_ok {
                let _ = writeln!(
                    out,
                    "\nReady: yes. Claude CLI primary with Local Ollama fallback."
                );
            } else {
                let _ = writeln!(
                    out,
                    "\nReady: yes. Claude CLI is available (retrieval: {}).",
                    self.retrieval_mode
                );
            }
        } else {
            let _ = writeln!(
                out,
                "\nReady: no. Fix the setup steps above, then run `s247 status` again."
            );
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ComponentState, MissingModel, ModelRole, OllamaProbe, Os, build_report, setup_steps,
    };
    use crate::config::{CliConfigOverrides, load_with};
    use crate::crawler::chunk::embedding_input;
    use crate::env::EnvSnapshot;
    use crate::hashing::sha256_hex;
    use crate::ollama::{DEFAULT_OLLAMA_URL, ModelInfo};
    use crate::storage::documents::{
        ChunkRecord, PageRecord, UpsertOutcome, replace_chunks, upsert_page,
    };
    use crate::storage::embeddings::{EmbeddingRow, pending_chunks, upsert_embeddings};
    use crate::storage::open;
    use crate::storage::runs::{RunCounters, RunStatus, finish_run, start_run};
    use tempfile::tempdir;

    fn both_models() -> Vec<MissingModel<'static>> {
        vec![
            MissingModel {
                role: ModelRole::Embedding,
                name: "nomic-embed-text",
            },
            MissingModel {
                role: ModelRole::Chat,
                name: "llama3.2",
            },
        ]
    }

    #[test]
    fn setup_steps_covers_each_os_and_failure_mode() {
        let all_models = both_models();
        let unreachable = OllamaProbe::Unreachable {
            reason: "not reachable (connection refused)".to_owned(),
        };

        let mac = setup_steps(Os::MacOs, &unreachable, &all_models, DEFAULT_OLLAMA_URL);
        assert_eq!(mac.len(), 4);
        assert!(mac[0].contains("brew install ollama"));
        assert!(mac[0].contains("https://ollama.com/download/mac"));
        assert!(mac[1].contains("open the Ollama app"));
        assert_eq!(
            mac[2],
            "Download the embedding model: ollama pull nomic-embed-text"
        );
        assert_eq!(mac[3], "Download the chat model: ollama pull llama3.2");

        let linux = setup_steps(Os::Linux, &unreachable, &all_models, DEFAULT_OLLAMA_URL);
        assert_eq!(linux.len(), 4);
        assert!(linux[0].contains("https://ollama.com/download/linux"));
        assert_eq!(linux[1], "Start Ollama: ollama serve");
        assert_eq!(linux[2], mac[2]);
        assert_eq!(linux[3], mac[3]);

        let other = setup_steps(
            Os::Other,
            &unreachable,
            &all_models,
            "http://localhost:11435",
        );
        assert_eq!(other.len(), 5);
        assert!(other[0].contains("https://ollama.com/download"));
        assert_eq!(other[1], "Start Ollama: ollama serve");
        assert!(other[4].contains("http://localhost:11435"));
        assert!(other[4].contains("Make sure Ollama listens there."));

        let invalid = OllamaProbe::Invalid {
            reason: "HTTP 500".to_owned(),
        };
        for os in [Os::MacOs, Os::Linux, Os::Other] {
            let steps = setup_steps(os, &invalid, &all_models, DEFAULT_OLLAMA_URL);
            assert_eq!(steps.len(), 1);
            assert!(steps[0].contains("Something answered at http://127.0.0.1:11434"));
            assert!(steps[0].contains("HTTP 500"));
            assert!(steps[0].contains("S247_OLLAMA_URL"));
        }

        let reachable = OllamaProbe::Reachable {
            version: "0.40.21".to_owned(),
            models: vec![],
        };
        let one = [MissingModel {
            role: ModelRole::Chat,
            name: "llama3.2",
        }];
        for os in [Os::MacOs, Os::Linux, Os::Other] {
            assert_eq!(
                setup_steps(os, &reachable, &one, DEFAULT_OLLAMA_URL),
                vec!["Download the chat model: ollama pull llama3.2"]
            );
            assert_eq!(
                setup_steps(os, &reachable, &all_models, DEFAULT_OLLAMA_URL),
                vec![
                    "Download the embedding model: ollama pull nomic-embed-text",
                    "Download the chat model: ollama pull llama3.2"
                ]
            );
            assert!(setup_steps(os, &reachable, &[], DEFAULT_OLLAMA_URL).is_empty());
        }
    }

    #[test]
    fn build_report_respects_model_matching_and_read_only_data_dir() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        let data_dir = tmp.path().join("missing_data");
        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", data_dir.to_str().expect("utf8")),
        ]);
        let cfg = load_with(&CliConfigOverrides::default(), &env, None, tmp.path()).expect("cfg");

        let probe_partial = OllamaProbe::Reachable {
            version: "0.40.21".to_owned(),
            models: vec![
                ModelInfo {
                    name: "nomic-embed-text:latest".to_owned(),
                    digest: None,
                },
                ModelInfo {
                    name: "llama3.2:1b".to_owned(),
                    digest: None,
                },
            ],
        };
        let report = build_report(&cfg, Os::Linux, &probe_partial);
        assert!(!data_dir.exists(), "status must not create data_dir");
        assert!(!cfg_dir.exists(), "status must not create config_dir");
        assert_eq!(report.data_dir.state, ComponentState::Configured);
        assert!(report.knowledge_base.is_none());
        assert!(!report.ready);
        assert_eq!(report.components.len(), 11);
        assert_eq!(report.components[10].id, "claude_cli");
        assert!(report.components.iter().all(|c| c.milestone.is_none()));
        assert_eq!(report.components[3].id, "database");
        assert_eq!(report.components[3].state, ComponentState::Configured);
        assert!(report.components[3].detail.ends_with("(not created yet)"));
        assert_eq!(report.components[4].id, "update");
        assert_eq!(report.components[4].state, ComponentState::Operational);
        assert_eq!(report.components[4].detail, "never run");
        assert_eq!(report.components[6].id, "embedding_model");
        assert_eq!(report.components[6].state, ComponentState::Available);
        assert_eq!(report.components[7].id, "chat_model");
        assert_eq!(report.components[7].state, ComponentState::Unavailable);
        assert_eq!(report.components[8].id, "search");
        assert_eq!(report.components[8].state, ComponentState::Configured);
        assert_eq!(report.components[8].detail, "nothing indexed yet");
        assert_eq!(report.components[9].id, "answers");
        assert_eq!(report.components[9].state, ComponentState::Unavailable);
        assert_eq!(report.components[9].detail, "needs the chat model llama3.2");
        assert_eq!(
            report.setup_steps,
            vec![
                "Download the chat model: ollama pull llama3.2",
                "Download the docs: s247 update",
                "Build the search index: s247 index",
            ]
        );

        let probe_ready = OllamaProbe::Reachable {
            version: "0.40.21".to_owned(),
            models: vec![
                ModelInfo {
                    name: "nomic-embed-text:latest".to_owned(),
                    digest: None,
                },
                ModelInfo {
                    name: "llama3.2:latest".to_owned(),
                    digest: None,
                },
            ],
        };
        let no_db_ready_models = build_report(&cfg, Os::MacOs, &probe_ready);
        assert!(!no_db_ready_models.ready);
        assert_eq!(no_db_ready_models.components[9].detail, "needs an index");
        assert_eq!(
            no_db_ready_models.setup_steps,
            vec![
                "Download the docs: s247 update",
                "Build the search index: s247 index",
            ]
        );
    }

    #[test]
    fn build_report_tracks_unindexed_partial_full_and_corrupt_db() {
        let tmp = tempdir().expect("tempdir");
        let cfg_dir = tmp.path().join("cfg");
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir).expect("create data_dir");
        let env = EnvSnapshot::from_pairs([
            ("S247_CONFIG_DIR", cfg_dir.to_str().expect("utf8")),
            ("S247_DATA_DIR", data_dir.to_str().expect("utf8")),
        ]);
        let cfg = load_with(&CliConfigOverrides::default(), &env, None, tmp.path()).expect("cfg");

        let probe_ready = OllamaProbe::Reachable {
            version: "0.40.21".to_owned(),
            models: vec![
                ModelInfo {
                    name: "nomic-embed-text:latest".to_owned(),
                    digest: None,
                },
                ModelInfo {
                    name: "llama3.2:latest".to_owned(),
                    digest: None,
                },
            ],
        };

        // 1. Seeded DB with 2 chunks, 0 embeddings.
        {
            let conn = open(&cfg.paths.db_path).expect("open db");
            let run_id = start_run(&conn, &["https://www.site24x7.com/help/".to_owned()], false)
                .expect("start_run");
            for (idx, (url, title)) in [
                ("https://www.site24x7.com/help/a.html", "Doc A"),
                ("https://www.site24x7.com/help/b.html", "Doc B"),
            ]
            .into_iter()
            .enumerate()
            {
                let UpsertOutcome::Inserted { id: doc_id } = upsert_page(
                    &conn,
                    &PageRecord {
                        canonical_url: url,
                        title,
                        description: None,
                        breadcrumbs: None,
                        clean_text: "body",
                        raw_sha256: "raw",
                        clean_sha256: url,
                        http_status: 200,
                        etag: None,
                        last_modified: None,
                    },
                    run_id,
                )
                .expect("upsert") else {
                    panic!("expected Inserted");
                };
                let hash = sha256_hex(embedding_input(title, "body").as_bytes());
                replace_chunks(
                    &conn,
                    doc_id,
                    &[ChunkRecord {
                        index: 0,
                        heading: Some(title),
                        section_path: title,
                        content: "body",
                        char_count: 4,
                        token_estimate: 1,
                        chunk_hash: &hash,
                        stable_chunk_id: &format!("s-{idx}"),
                    }],
                )
                .expect("chunks");
            }
            finish_run(
                &conn,
                run_id,
                RunStatus::Completed,
                &RunCounters {
                    visited: 2,
                    new: 2,
                    ..RunCounters::default()
                },
                None,
            )
            .expect("finish");
        }

        let unindexed = build_report(&cfg, Os::Linux, &probe_ready);
        assert!(!unindexed.ready);
        let kb = unindexed.knowledge_base.as_ref().expect("kb");
        assert_eq!(kb.documents.active, 2);
        assert_eq!(kb.chunks, 2);
        assert_eq!(kb.embedded_current, 0);
        assert_eq!(unindexed.components[3].state, ComponentState::Operational);
        assert!(
            unindexed.components[3]
                .detail
                .ends_with(": 2 active documents, 2 chunks")
        );
        assert_eq!(unindexed.components[4].state, ComponentState::Operational);
        assert!(
            unindexed.components[4]
                .detail
                .starts_with("last run #1 COMPLETED at ")
        );
        assert!(unindexed.components[4].detail.ends_with(", 2 pages"));
        assert_eq!(unindexed.components[8].state, ComponentState::Configured);
        assert_eq!(unindexed.components[8].detail, "nothing indexed yet");
        assert_eq!(unindexed.components[9].state, ComponentState::Unavailable);
        assert_eq!(unindexed.components[9].detail, "needs an index");
        assert_eq!(
            unindexed.setup_steps,
            vec!["Build the search index: s247 index"]
        );

        // 2. Partly indexed (1 of 2 chunks embedded).
        {
            let conn = open(&cfg.paths.db_path).expect("open db");
            let pending = pending_chunks(&conn, "nomic-embed-text", None, true).expect("pending");
            let first = &pending[0];
            upsert_embeddings(
                &conn,
                &[EmbeddingRow {
                    chunk_id: first.chunk_id,
                    stable_chunk_id: &first.stable_chunk_id,
                    chunk_hash: &first.chunk_hash,
                    model_name: "nomic-embed-text",
                    model_digest: Some("sha256:d"),
                    vector: &[1.0, 0.0],
                }],
            )
            .expect("upsert one");
        }

        let partial = build_report(&cfg, Os::Linux, &probe_ready);
        assert!(partial.ready);
        assert_eq!(partial.components[8].state, ComponentState::Available);
        assert_eq!(
            partial.components[8].detail,
            "1/2 chunks embedded; run `s247 index` to finish"
        );
        assert_eq!(partial.components[9].state, ComponentState::Operational);
        assert_eq!(
            partial.setup_steps,
            vec!["Build the search index: s247 index"]
        );

        // 3. Fully indexed (2 of 2 chunks embedded).
        {
            let conn = open(&cfg.paths.db_path).expect("open db");
            let pending = pending_chunks(&conn, "nomic-embed-text", None, false).expect("pending");
            assert_eq!(pending.len(), 1);
            upsert_embeddings(
                &conn,
                &[EmbeddingRow {
                    chunk_id: pending[0].chunk_id,
                    stable_chunk_id: &pending[0].stable_chunk_id,
                    chunk_hash: &pending[0].chunk_hash,
                    model_name: "nomic-embed-text",
                    model_digest: Some("sha256:d"),
                    vector: &[0.0, 1.0],
                }],
            )
            .expect("upsert second");
        }

        let full = build_report(&cfg, Os::MacOs, &probe_ready);
        assert!(full.ready);
        assert!(full.setup_steps.is_empty());
        assert_eq!(full.components[8].state, ComponentState::Operational);
        assert_eq!(
            full.components[8].detail,
            "2/2 chunks embedded with nomic-embed-text"
        );
        let rendered = full.render_human();
        assert!(rendered.contains("Ready: yes. Local AI is available."));
        assert!(rendered.contains("Configuration         OPERATIONAL      defaults"));
        assert!(rendered.contains("Knowledge base        OPERATIONAL"));
        assert!(rendered.contains("Documentation update  OPERATIONAL      last run #1 COMPLETED"));
        assert!(rendered.contains(
            "Index and search      OPERATIONAL      2/2 chunks embedded with nomic-embed-text"
        ));
        assert!(rendered.contains("Ask, explain, chat    OPERATIONAL"));

        // 4. Corrupt DB becomes component detail, not a panic or error.
        std::fs::write(&cfg.paths.db_path, "not a sqlite file").expect("corrupt db");
        let corrupt = build_report(&cfg, Os::Linux, &probe_ready);
        assert!(!corrupt.ready);
        assert!(corrupt.knowledge_base.is_none());
        assert_eq!(corrupt.components[3].state, ComponentState::Unavailable);
        assert!(
            corrupt.components[3]
                .detail
                .contains(&cfg.paths.db_path.display().to_string())
        );
    }
}
