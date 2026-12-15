use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::ValueEnum;
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::AppError;

pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:8787/callback";

/// Default read-only OAuth scopes required for Site24x7 CLI operations.
pub fn default_scopes() -> Vec<String> {
    vec![
        "Site24x7.Admin.Read".to_string(),
        "Site24x7.Reports.Read".to_string(),
        "Site24x7.Operations.Read".to_string(),
    ]
}

/// Extended OAuth scopes requested when `s247 auth login --write` is passed, enabling
/// IT Automation creation and monitor action mapping.
pub fn write_scopes() -> Vec<String> {
    let mut scopes = default_scopes();
    for extra in [
        "Site24x7.Account.Read",
        "Site24x7.Operations.Create",
        "Site24x7.Operations.Update",
        "Site24x7.Operations.Delete",
        "Site24x7.Admin.Update",
    ] {
        if !scopes.iter().any(|s| s == extra) {
            scopes.push(extra.to_string());
        }
    }
    scopes
}

fn default_redirect_uri() -> String {
    DEFAULT_REDIRECT_URI.to_string()
}

/// Supported Zoho / Site24x7 regional data centers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum DataCenter {
    #[default]
    Com,
    In,
    Eu,
    Au,
    Jp,
    Cn,
}

impl DataCenter {
    /// Returns the canonical lowercase identifier for this data center.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Com => "com",
            Self::In => "in",
            Self::Eu => "eu",
            Self::Au => "au",
            Self::Jp => "jp",
            Self::Cn => "cn",
        }
    }

    /// Returns the Zoho OAuth accounts base URL for this data center.
    pub fn accounts_base_url(&self) -> &'static str {
        match self {
            Self::Com => "https://accounts.zoho.com",
            Self::In => "https://accounts.zoho.in",
            Self::Eu => "https://accounts.zoho.eu",
            Self::Au => "https://accounts.zoho.com.au",
            Self::Jp => "https://accounts.zoho.jp",
            Self::Cn => "https://accounts.zoho.com.cn",
        }
    }

    /// Returns the Site24x7 REST API base URL for this data center.
    pub fn api_base_url(&self) -> &'static str {
        match self {
            Self::Com => "https://www.site24x7.com/api",
            Self::In => "https://www.site24x7.in/api",
            Self::Eu => "https://www.site24x7.eu/api",
            Self::Au => "https://www.site24x7.com.au/api",
            Self::Jp => "https://www.site24x7.jp/api",
            Self::Cn => "https://www.site24x7.cn/api",
        }
    }

    /// Attempts to resolve a `DataCenter` from Zoho's `accounts-server` callback parameter.
    pub fn from_accounts_server(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }

        let host = if trimmed.contains("://") {
            Url::parse(trimmed)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        } else {
            Some(
                trimmed
                    .split('/')
                    .next()
                    .unwrap_or(trimmed)
                    .to_ascii_lowercase(),
            )
        }?;

        match host.as_str() {
            "accounts.zoho.com" => Some(Self::Com),
            "accounts.zoho.in" => Some(Self::In),
            "accounts.zoho.eu" => Some(Self::Eu),
            "accounts.zoho.com.au" => Some(Self::Au),
            "accounts.zoho.jp" => Some(Self::Jp),
            "accounts.zoho.com.cn" => Some(Self::Cn),
            _ => None,
        }
    }

    /// Attempts to resolve a `DataCenter` from Zoho's `location` callback parameter.
    pub fn from_location(loc: &str) -> Option<Self> {
        match loc.trim().to_ascii_lowercase().as_str() {
            "us" | "com" => Some(Self::Com),
            "in" => Some(Self::In),
            "eu" => Some(Self::Eu),
            "au" => Some(Self::Au),
            "jp" => Some(Self::Jp),
            "cn" => Some(Self::Cn),
            _ => None,
        }
    }
}

impl fmt::Display for DataCenter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DataCenter {
    type Err = AppError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "com" => Ok(Self::Com),
            "in" => Ok(Self::In),
            "eu" => Ok(Self::Eu),
            "au" => Ok(Self::Au),
            "jp" => Ok(Self::Jp),
            "cn" => Ok(Self::Cn),
            other => Err(AppError::InvalidDataCenter(other.to_string())),
        }
    }
}

fn default_outage_report_path() -> String {
    "/reports/outages/{monitor_id}".to_string()
}

fn default_threshold_profiles_path() -> String {
    "/threshold_profiles".to_string()
}

fn default_notification_profiles_path() -> String {
    "/notification_profiles".to_string()
}

fn default_user_groups_path() -> String {
    "/user_groups".to_string()
}

fn default_thirdparty_integrations_path() -> String {
    "/third_party_services".to_string()
}

fn default_alert_logs_path() -> String {
    "/reports/alert_logs".to_string()
}

fn default_maintenance_path() -> String {
    "/maintenance".to_string()
}

fn default_dependency_tree_path() -> String {
    "/monitors/dependency_tree/{monitor_id}".to_string()
}

fn default_apm_service_map_path() -> String {
    "/apm/service_maps/{monitor_id}".to_string()
}

fn default_network_layer2_map_path() -> String {
    "/network/layer2_map/{monitor_id}".to_string()
}

fn default_audit_logs_path() -> String {
    "/audit_logs".to_string()
}

fn default_infra_events_path() -> String {
    "/reports/events".to_string()
}

fn default_azure_activity_logs_path() -> String {
    "/azure/activity_logs".to_string()
}

fn default_it_automation_path() -> String {
    "/it_automation".to_string()
}

/// Optional Site24x7 RCA endpoint path overrides loaded from `[rca_endpoints]` in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RcaEndpointConfig {
    #[serde(default = "default_outage_report_path")]
    pub outage_report_path: String,
    #[serde(default = "default_threshold_profiles_path")]
    pub threshold_profiles_path: String,
    #[serde(default = "default_notification_profiles_path")]
    pub notification_profiles_path: String,
    #[serde(default = "default_user_groups_path")]
    pub user_groups_path: String,
    #[serde(default = "default_thirdparty_integrations_path")]
    pub thirdparty_integrations_path: String,
    #[serde(default = "default_alert_logs_path")]
    pub alert_logs_path: String,
    #[serde(default = "default_maintenance_path")]
    pub maintenance_path: String,
    #[serde(default = "default_dependency_tree_path")]
    pub dependency_tree_path: String,
    #[serde(default = "default_apm_service_map_path")]
    pub apm_service_map_path: String,
    #[serde(default = "default_network_layer2_map_path")]
    pub network_layer2_map_path: String,
    #[serde(default = "default_audit_logs_path")]
    pub audit_logs_path: String,
    #[serde(default = "default_infra_events_path")]
    pub infra_events_path: String,
    #[serde(default = "default_azure_activity_logs_path")]
    pub azure_activity_logs_path: String,
    #[serde(default = "default_it_automation_path")]
    pub it_automation_path: String,
}

impl Default for RcaEndpointConfig {
    fn default() -> Self {
        Self {
            outage_report_path: default_outage_report_path(),
            threshold_profiles_path: default_threshold_profiles_path(),
            notification_profiles_path: default_notification_profiles_path(),
            user_groups_path: default_user_groups_path(),
            thirdparty_integrations_path: default_thirdparty_integrations_path(),
            alert_logs_path: default_alert_logs_path(),
            maintenance_path: default_maintenance_path(),
            dependency_tree_path: default_dependency_tree_path(),
            apm_service_map_path: default_apm_service_map_path(),
            network_layer2_map_path: default_network_layer2_map_path(),
            audit_logs_path: default_audit_logs_path(),
            infra_events_path: default_infra_events_path(),
            azure_activity_logs_path: default_azure_activity_logs_path(),
            it_automation_path: default_it_automation_path(),
        }
    }
}

/// Persistent and runtime configuration for `s247`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,

    #[serde(default)]
    pub dc: DataCenter,

    #[serde(default = "default_redirect_uri")]
    pub redirect_uri: String,

    #[serde(default = "default_scopes")]
    pub scopes: Vec<String>,

    #[serde(default)]
    pub rca_endpoints: RcaEndpointConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            client_id: None,
            client_secret: None,
            dc: DataCenter::default(),
            redirect_uri: default_redirect_uri(),
            scopes: default_scopes(),
            rca_endpoints: RcaEndpointConfig::default(),
        }
    }
}

impl AppConfig {
    /// Returns the OS-standard configuration directory for `s247`.
    pub fn config_dir() -> Result<PathBuf, AppError> {
        ProjectDirs::from("com", "s247", "s247")
            .map(|dirs| dirs.config_dir().to_path_buf())
            .ok_or_else(|| {
                AppError::Config("Could not determine OS configuration directory".to_string())
            })
    }

    /// Returns the default `config.toml` file path.
    pub fn config_file_path() -> Result<PathBuf, AppError> {
        Ok(Self::config_dir()?.join("config.toml"))
    }

    /// Loads configuration applying precedence:
    /// 1. Explicit CLI overrides (`dc_override`)
    /// 2. Environment variables (`S247_CLIENT_ID`, `S247_CLIENT_SECRET`, `S247_DC`, `S247_REDIRECT_URI`)
    /// 3. `config.toml` at the OS config directory
    /// 4. Built-in defaults
    pub fn load(dc_override: Option<DataCenter>) -> Result<Self, AppError> {
        let path = Self::config_file_path()?;
        Self::load_from_with_env(&path, dc_override, |key| std::env::var(key).ok())
    }

    /// Loads configuration from a specific path without applying environment variables.
    /// Useful when persisting CLI updates to `config.toml` without baking transient env vars into the file.
    pub fn load_file_only(path: &Path) -> Result<Self, AppError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        Ok(toml::from_str(&raw)?)
    }

    /// Loads configuration from `config_path`, overlaid with environment lookups via `env_fn`
    /// and an optional CLI `dc_override`.
    pub fn load_from_with_env(
        config_path: &Path,
        dc_override: Option<DataCenter>,
        env_fn: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, AppError> {
        let mut cfg = Self::load_file_only(config_path)?;

        if let Some(val) = non_empty(env_fn("S247_CLIENT_ID")) {
            cfg.client_id = Some(val);
        }
        if let Some(val) = non_empty(env_fn("S247_CLIENT_SECRET")) {
            cfg.client_secret = Some(val);
        }
        if let Some(val) = non_empty(env_fn("S247_DC")) {
            cfg.dc = val.parse()?;
        }
        if let Some(val) = non_empty(env_fn("S247_REDIRECT_URI")) {
            cfg.redirect_uri = val;
        }

        if let Some(dc) = dc_override {
            cfg.dc = dc;
        }

        if cfg.scopes.is_empty() {
            cfg.scopes = default_scopes();
        }
        if cfg.redirect_uri.trim().is_empty() {
            cfg.redirect_uri = default_redirect_uri();
        }

        Ok(cfg)
    }

    /// Saves configuration to the default `config.toml` path with `0600` permissions on Unix.
    pub fn save(&self) -> Result<PathBuf, AppError> {
        let path = Self::config_file_path()?;
        self.save_to(&path)?;
        Ok(path)
    }

    /// Saves configuration to `path`, creating parent directories and restricting permissions to `0600` on Unix.
    pub fn save_to(&self, path: &Path) -> Result<(), AppError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized = toml::to_string_pretty(self)?;
        write_secret_file(path, serialized.as_bytes())
    }

    /// Validates that both `client_id` and `client_secret` are configured and non-empty.
    pub fn require_client_credentials(&self) -> Result<(&str, &str), AppError> {
        let id = self
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let secret = self
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        match (id, secret) {
            (Some(id), Some(secret)) => Ok((id, secret)),
            _ => {
                let config_path = Self::config_file_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "<config_dir>/config.toml".to_string());
                Err(AppError::MissingClientCredentials { config_path })
            }
        }
    }
}

/// Masks a sensitive identifier (such as a Zoho client ID) for safe terminal output.
pub fn mask_secret(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len().max(4));
    }
    let prefix: String = chars.iter().take(6).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{prefix}...{suffix}")
}

/// Writes bytes to `path` with `0600` permissions on Unix so secrets are never world-readable.
pub(crate) fn write_secret_file(path: &Path, contents: &[u8]) -> Result<(), AppError> {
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
        file.sync_all()?;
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
        file.sync_all()?;
    }

    Ok(())
}

fn non_empty(val: Option<String>) -> Option<String> {
    val.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_file(name: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("s247-config-test-{}-{id}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir.join(name)
    }

    #[test]
    fn datacenter_urls_match_all_regions() {
        let cases = [
            (
                DataCenter::Com,
                "https://accounts.zoho.com",
                "https://www.site24x7.com/api",
            ),
            (
                DataCenter::In,
                "https://accounts.zoho.in",
                "https://www.site24x7.in/api",
            ),
            (
                DataCenter::Eu,
                "https://accounts.zoho.eu",
                "https://www.site24x7.eu/api",
            ),
            (
                DataCenter::Au,
                "https://accounts.zoho.com.au",
                "https://www.site24x7.com.au/api",
            ),
            (
                DataCenter::Jp,
                "https://accounts.zoho.jp",
                "https://www.site24x7.jp/api",
            ),
            (
                DataCenter::Cn,
                "https://accounts.zoho.com.cn",
                "https://www.site24x7.cn/api",
            ),
        ];

        for (dc, accounts, api) in cases {
            assert_eq!(dc.accounts_base_url(), accounts);
            assert_eq!(dc.api_base_url(), api);
        }
    }

    #[test]
    fn datacenter_from_accounts_server_and_location() {
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.com"),
            Some(DataCenter::Com)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.in/"),
            Some(DataCenter::In)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.eu"),
            Some(DataCenter::Eu)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.com.au"),
            Some(DataCenter::Au)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.jp"),
            Some(DataCenter::Jp)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://accounts.zoho.com.cn"),
            Some(DataCenter::Cn)
        );
        assert_eq!(
            DataCenter::from_accounts_server("accounts.zoho.eu"),
            Some(DataCenter::Eu)
        );
        assert_eq!(
            DataCenter::from_accounts_server("https://evil.example.com"),
            None
        );

        assert_eq!(DataCenter::from_location("us"), Some(DataCenter::Com));
        assert_eq!(DataCenter::from_location("COM"), Some(DataCenter::Com));
        assert_eq!(DataCenter::from_location("in"), Some(DataCenter::In));
        assert_eq!(DataCenter::from_location("eu"), Some(DataCenter::Eu));
        assert_eq!(DataCenter::from_location("au"), Some(DataCenter::Au));
        assert_eq!(DataCenter::from_location("jp"), Some(DataCenter::Jp));
        assert_eq!(DataCenter::from_location("cn"), Some(DataCenter::Cn));
        assert_eq!(DataCenter::from_location("unknown"), None);
    }

    #[test]
    fn config_precedence_cli_overrides_env_overrides_file() {
        let path = temp_file("config.toml");
        let file_cfg = AppConfig {
            client_id: Some("file-client-id".to_string()),
            client_secret: Some("file-secret".to_string()),
            dc: DataCenter::In,
            redirect_uri: "http://127.0.0.1:9000/cb".to_string(),
            scopes: default_scopes(),
            rca_endpoints: RcaEndpointConfig::default(),
        };
        file_cfg.save_to(&path).expect("save config");

        let env_map = HashMap::from([
            ("S247_CLIENT_ID", "env-client-id".to_string()),
            ("S247_DC", "eu".to_string()),
        ]);

        // Env overrides file
        let loaded = AppConfig::load_from_with_env(&path, None, |k| env_map.get(k).cloned())
            .expect("load config");
        assert_eq!(loaded.client_id.as_deref(), Some("env-client-id"));
        assert_eq!(loaded.client_secret.as_deref(), Some("file-secret"));
        assert_eq!(loaded.dc, DataCenter::Eu);
        assert_eq!(loaded.redirect_uri, "http://127.0.0.1:9000/cb");

        // CLI flag overrides env and file
        let loaded_cli =
            AppConfig::load_from_with_env(&path, Some(DataCenter::Jp), |k| env_map.get(k).cloned())
                .expect("load config with cli override");
        assert_eq!(loaded_cli.dc, DataCenter::Jp);

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }

    #[cfg(unix)]
    #[test]
    fn config_saved_with_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_file("secret-config.toml");
        let cfg = AppConfig {
            client_id: Some("1000.TEST".to_string()),
            client_secret: Some("super-secret".to_string()),
            ..Default::default()
        };
        cfg.save_to(&path).expect("save config");

        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let _ = fs::remove_dir_all(path.parent().expect("parent"));
    }
}
