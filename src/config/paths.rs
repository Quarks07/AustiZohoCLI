use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::Serialize;

use crate::config::ConfigError;
use crate::env::EnvSnapshot;

const APP_NAME: &str = "s247";
const DB_FILENAME: &str = "s247.db";

/// Resolved filesystem paths for the application.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
}

/// Resolves a path relative to `cwd` if it is not already absolute.
pub(crate) fn resolve_against_cwd(raw: &Path, cwd: &Path) -> PathBuf {
    if raw.is_relative() {
        cwd.join(raw)
    } else {
        raw.to_path_buf()
    }
}

/// Resolves the configuration directory from `S247_CONFIG_DIR` or platform defaults.
pub(crate) fn resolve_config_dir_with(
    env: &EnvSnapshot,
    project_dirs: Option<&ProjectDirs>,
    cwd: &Path,
) -> Result<PathBuf, ConfigError> {
    if let Some(raw) = env.get("S247_CONFIG_DIR") {
        if raw.trim().is_empty() {
            return Err(ConfigError::InvalidValue {
                key: "S247_CONFIG_DIR",
                value: raw.to_owned(),
                origin: "env S247_CONFIG_DIR".to_owned(),
                reason: "must not be whitespace-only".to_owned(),
            });
        }
        Ok(resolve_against_cwd(Path::new(raw), cwd))
    } else if let Some(dirs) = project_dirs {
        Ok(dirs.config_dir().to_path_buf())
    } else {
        Err(ConfigError::MissingPlatformDir {
            kind: "config",
            env_var: "S247_CONFIG_DIR",
        })
    }
}

/// Resolves the data directory from a merged `paths.data_dir` override or platform defaults.
pub(crate) fn resolve_data_dir_with(
    merged_data_dir: &str,
    origin: &str,
    project_dirs: Option<&ProjectDirs>,
    cwd: &Path,
) -> Result<PathBuf, ConfigError> {
    if !merged_data_dir.is_empty() {
        if merged_data_dir.trim().is_empty() {
            return Err(ConfigError::InvalidValue {
                key: "paths.data_dir",
                value: merged_data_dir.to_owned(),
                origin: origin.to_owned(),
                reason: "must not be whitespace-only".to_owned(),
            });
        }
        Ok(resolve_against_cwd(Path::new(merged_data_dir), cwd))
    } else if let Some(dirs) = project_dirs {
        Ok(dirs.data_dir().to_path_buf())
    } else {
        Err(ConfigError::MissingPlatformDir {
            kind: "data",
            env_var: "S247_DATA_DIR",
        })
    }
}

/// Builds `AppPaths` using pre-resolved `config_dir` and `data_dir`.
pub(crate) fn build_app_paths(config_dir: PathBuf, data_dir: PathBuf) -> AppPaths {
    let db_path = data_dir.join(DB_FILENAME);
    AppPaths {
        config_dir,
        data_dir,
        db_path,
    }
}

/// Convenience helper for resolving platform `ProjectDirs`.
pub(crate) fn platform_project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from("", "", APP_NAME)
}

#[cfg(test)]
mod tests {
    use super::{build_app_paths, resolve_config_dir_with, resolve_data_dir_with};
    use crate::config::ConfigError;
    use crate::env::EnvSnapshot;
    use std::path::{Path, PathBuf};

    #[test]
    fn missing_project_dirs_without_overrides_names_env_var() {
        let env = EnvSnapshot::default();
        let cwd = Path::new("/tmp/work");

        let cfg_err = resolve_config_dir_with(&env, None, cwd).expect_err("should fail");
        assert!(matches!(
            cfg_err,
            ConfigError::MissingPlatformDir {
                env_var: "S247_CONFIG_DIR",
                ..
            }
        ));
        assert!(cfg_err.to_string().contains("S247_CONFIG_DIR"));

        let data_err = resolve_data_dir_with("", "default", None, cwd).expect_err("should fail");
        assert!(matches!(
            data_err,
            ConfigError::MissingPlatformDir {
                env_var: "S247_DATA_DIR",
                ..
            }
        ));
        assert!(data_err.to_string().contains("S247_DATA_DIR"));
    }

    #[test]
    fn overrides_work_even_without_project_dirs_and_resolve_relative_paths() {
        let env = EnvSnapshot::from_pairs([("S247_CONFIG_DIR", "rel_cfg")]);
        let cwd = Path::new("/tmp/project");

        let cfg_dir = resolve_config_dir_with(&env, None, cwd).expect("config dir");
        assert_eq!(cfg_dir, PathBuf::from("/tmp/project/rel_cfg"));

        let data_dir =
            resolve_data_dir_with("rel_data", "flag --data-dir", None, cwd).expect("data dir");
        assert_eq!(data_dir, PathBuf::from("/tmp/project/rel_data"));

        let paths = build_app_paths(cfg_dir, data_dir);
        assert_eq!(
            paths.db_path,
            PathBuf::from("/tmp/project/rel_data/s247.db")
        );
    }
}
