use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::config::{ConfigFileInfo, ConfigFileState, ConfigReport};
use crate::ollama::{
    DEFAULT_OLLAMA_URL, ModelInfo, OllamaClient, OllamaError, Timeouts, has_model,
};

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

/// Full status report for `s247 status` (human and JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusReport {
    pub version: String,
    pub platform: PlatformInfo,
    pub config_file: ConfigFileInfo,
    pub data_dir: DataDirStatus,
    pub components: Vec<StatusComponent>,
    pub setup_steps: Vec<String>,
    pub ready: bool,
}

/// Probes Ollama and constructs the full read-only `StatusReport`.
pub fn collect_status(config_report: &ConfigReport) -> StatusReport {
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
    build_report(config_report, Os::current(), &probe)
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

/// Builds a `StatusReport` from config, OS, and a precomputed `OllamaProbe`.
pub fn build_report(config_report: &ConfigReport, os: Os, probe: &OllamaProbe) -> StatusReport {
    let version = env!("CARGO_PKG_VERSION").to_owned();
    let data_dir = inspect_data_dir(&config_report.paths.data_dir);
    let url = config_report.endpoint.as_str();
    let embedding_name = &config_report.config.ollama.embedding_model;
    let chat_name = &config_report.config.ollama.chat_model;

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

    let setup_steps = setup_steps(os, probe, &missing, url);
    let ready = ollama_state == ComponentState::Available
        && embed_state == ComponentState::Available
        && chat_state == ComponentState::Available;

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
            state: ComponentState::NotImplemented,
            detail: format!("{} (planned for M2)", config_report.paths.db_path.display()),
            milestone: Some("M2".to_owned()),
        },
        StatusComponent {
            id: "update",
            label: "Documentation update",
            state: ComponentState::NotImplemented,
            detail: "planned for M2".to_owned(),
            milestone: Some("M2".to_owned()),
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
            state: ComponentState::NotImplemented,
            detail: "planned for M3".to_owned(),
            milestone: Some("M3".to_owned()),
        },
        StatusComponent {
            id: "answers",
            label: "Ask, explain, chat",
            state: ComponentState::NotImplemented,
            detail: "planned for M4-M5".to_owned(),
            milestone: Some("M4-M5".to_owned()),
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
        components,
        setup_steps,
        ready,
    }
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
            let _ = writeln!(out, "\nReady: yes. Local AI is available.");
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
    use crate::env::EnvSnapshot;
    use crate::ollama::{DEFAULT_OLLAMA_URL, ModelInfo};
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
        assert!(!report.ready);
        assert_eq!(report.components.len(), 10);
        assert_eq!(report.components[6].id, "embedding_model");
        assert_eq!(report.components[6].state, ComponentState::Available);
        assert_eq!(report.components[7].id, "chat_model");
        assert_eq!(report.components[7].state, ComponentState::Unavailable);
        assert_eq!(
            report.setup_steps,
            vec!["Download the chat model: ollama pull llama3.2"]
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
        let ready_report = build_report(&cfg, Os::MacOs, &probe_ready);
        assert!(ready_report.ready);
        assert!(ready_report.setup_steps.is_empty());
        let rendered = ready_report.render_human();
        assert!(rendered.contains("Ready: yes. Local AI is available."));
        assert!(rendered.contains("Configuration         OPERATIONAL      defaults"));
        assert!(rendered.contains("Documentation update  NOT_IMPLEMENTED  planned for M2"));
    }
}
