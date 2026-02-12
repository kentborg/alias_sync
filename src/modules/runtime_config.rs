//! Configuration handling for alias-sync.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::constants::{ALIAS_FILE_PATH, CONFIG_DIR, SERVER_PID_PATH, SYNC_LOCK_PATH, VAR_LIB_DIR};

/// Resolve a path constant relative to a base path.
///
/// Strips the leading `/` from the path and joins with base_path.
/// Used by both `Config` methods and installation logic that runs
/// before a config file exists.
pub fn resolve_path(base_path: &Path, path: &str) -> PathBuf {
    let stripped = path.strip_prefix('/').unwrap_or(path);
    base_path.join(stripped)
}

/// Runtime configuration loaded from file plus CLI arguments.
#[derive(Debug)]
pub struct Config {
    base_path: PathBuf,
    pub listen_port: u16,
    pub peer_address: String,
}

/// Configuration file format (TOML).
#[derive(Debug, Deserialize)]
struct ConfigFile {
    listen_port: u16,
    peer_address: String,
}

/// Validation error for a specific path or configuration item.
#[derive(Debug)]
pub struct ConfigError {
    pub path: PathBuf,
    pub message: String,
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Load configuration from the config file under base_path.
    ///
    /// The config file is expected at `{base_path}/etc/alias_sync/config.toml`.
    pub fn load(base_path: &Path) -> Result<Self> {
        let base_path = base_path.to_path_buf();
        let config_file_path = resolve_path(&base_path, CONFIG_DIR).join("config.toml");

        let contents = fs::read_to_string(&config_file_path).with_context(|| {
            format!("Failed to read config file: {}", config_file_path.display())
        })?;

        let config_file: ConfigFile = toml::from_str(&contents).with_context(|| {
            format!(
                "Failed to parse config file: {}",
                config_file_path.display()
            )
        })?;

        Ok(Config {
            base_path,
            listen_port: config_file.listen_port,
            peer_address: config_file.peer_address,
        })
    }

    /// Returns a reference to the base path.
    pub fn base_path(&self) -> &Path {
        &self.base_path
    }

    /// Resolve a path constant relative to this config's base_path.
    ///
    /// Delegates to the module-level `resolve_path()` function.
    pub fn resolve_path(&self, path: &str) -> PathBuf {
        resolve_path(&self.base_path, path)
    }

    /// Returns the resolved config directory path.
    pub fn config_dir(&self) -> PathBuf {
        self.resolve_path(CONFIG_DIR)
    }

    /// Returns the resolved var/lib directory path.
    pub fn var_lib_dir(&self) -> PathBuf {
        self.resolve_path(VAR_LIB_DIR)
    }

    /// Returns the resolved alias file path.
    pub fn alias_file(&self) -> PathBuf {
        self.resolve_path(ALIAS_FILE_PATH)
    }

    /// Returns the resolved server PID file path.
    pub fn server_pid_file(&self) -> PathBuf {
        self.resolve_path(SERVER_PID_PATH)
    }

    /// Returns the resolved sync lock file path.
    pub fn sync_lock_file(&self) -> PathBuf {
        self.resolve_path(SYNC_LOCK_PATH)
    }

    /// Validate that all required paths exist and are accessible.
    ///
    /// Returns a list of all validation errors found.
    pub fn validate(&self) -> Result<(), Vec<ConfigError>> {
        let mut errors = Vec::new();

        // Config directory must exist and be readable.
        let config_dir = self.config_dir();
        if !config_dir.exists() {
            errors.push(ConfigError {
                path: config_dir,
                message: "Directory does not exist".to_string(),
            });
        } else if !config_dir.is_dir() {
            errors.push(ConfigError {
                path: config_dir,
                message: "Path exists but is not a directory".to_string(),
            });
        } else {
            if let Err(e) = fs::read_dir(&config_dir) {
                errors.push(ConfigError {
                    path: config_dir.clone(),
                    message: format!("Directory is not readable: {e}"),
                });
            }
            // Config file: load() already parsed it, but confirm it is
            // still present so the report covers every required path.
            let config_file = config_dir.join("config.toml");
            if let Err(e) = fs::File::open(&config_file) {
                errors.push(ConfigError {
                    path: config_file,
                    message: format!("Config file not accessible: {e}"),
                });
            }
        }

        // Var/lib directory must exist and be writable.
        let var_lib_dir = self.var_lib_dir();
        if !var_lib_dir.exists() {
            errors.push(ConfigError {
                path: var_lib_dir,
                message: "Directory does not exist".to_string(),
            });
        } else if !var_lib_dir.is_dir() {
            errors.push(ConfigError {
                path: var_lib_dir,
                message: "Path exists but is not a directory".to_string(),
            });
        } else {
            // Probe writability by creating and removing a temp file.
            // A stray .write_test is harmless if the process is killed mid-check.
            let test_file = var_lib_dir.join(".write_test");
            match fs::write(&test_file, b"test") {
                Ok(()) => {
                    let _ = fs::remove_file(&test_file);
                }
                Err(_) => {
                    errors.push(ConfigError {
                        path: var_lib_dir,
                        message: "Directory is not writable".to_string(),
                    });
                }
            }
        }

        // Parent directory of PID file must exist and be writable.
        let pid_file = self.server_pid_file();
        if let Some(parent) = pid_file.parent() {
            let parent_buf = parent.to_path_buf();
            if !parent.exists() {
                errors.push(ConfigError {
                    path: parent_buf,
                    message: "PID file parent directory does not exist".to_string(),
                });
            } else if !parent.is_dir() {
                errors.push(ConfigError {
                    path: parent_buf,
                    message: "PID file parent path is not a directory".to_string(),
                });
            } else {
                let test_file = parent.join(".write_test");
                match fs::write(&test_file, b"test") {
                    Ok(()) => {
                        let _ = fs::remove_file(&test_file);
                    }
                    Err(_) => {
                        errors.push(ConfigError {
                            path: parent_buf,
                            message: "PID file parent directory is not writable".to_string(),
                        });
                    }
                }
            }
        }

        // TODO: Check mTLS key files when mTLS is implemented.

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "runtime_config_tests.rs"]
mod tests;
