//! Configuration handling for alias-sync.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use super::constants::{
    ALIAS_FILE_PATH, CLIENT_PID_PATH, CONFIG_DIR, SERVER_PID_PATH, VAR_LIB_DIR,
};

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

impl Config {
    /// Load configuration from the config file under base_path.
    ///
    /// The config file is expected at `{base_path}/etc/alias_sync/config.toml`.
    pub fn load(base_path: &Path) -> Result<Self> {
        let base_path = base_path.to_path_buf();
        let config_file_path =
            Self::resolve_path_static(&base_path, CONFIG_DIR).join("config.toml");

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

    /// Resolve a path constant relative to base_path.
    ///
    /// Strips the leading `/` from the path and joins with base_path.
    pub fn resolve_path(&self, path: &str) -> PathBuf {
        Self::resolve_path_static(&self.base_path, path)
    }

    /// Static version for use before Config is constructed.
    fn resolve_path_static(base_path: &Path, path: &str) -> PathBuf {
        let stripped = path.strip_prefix('/').unwrap_or(path);
        base_path.join(stripped)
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

    /// Returns the resolved client PID file path.
    pub fn client_pid_file(&self) -> PathBuf {
        self.resolve_path(CLIENT_PID_PATH)
    }

    /// Validate that all required paths exist and are accessible.
    ///
    /// Returns a list of all validation errors found.
    pub fn validate(&self) -> Result<(), Vec<ConfigError>> {
        let mut errors = Vec::new();

        // Config directory must exist and be readable
        let config_dir = self.config_dir();
        if !config_dir.exists() {
            errors.push(ConfigError {
                path: config_dir.clone(),
                message: "Directory does not exist".to_string(),
            });
        } else if !config_dir.is_dir() {
            errors.push(ConfigError {
                path: config_dir.clone(),
                message: "Path exists but is not a directory".to_string(),
            });
        }

        // Var/lib directory must exist and be writable
        let var_lib_dir = self.var_lib_dir();
        if !var_lib_dir.exists() {
            errors.push(ConfigError {
                path: var_lib_dir.clone(),
                message: "Directory does not exist".to_string(),
            });
        } else if !var_lib_dir.is_dir() {
            errors.push(ConfigError {
                path: var_lib_dir.clone(),
                message: "Path exists but is not a directory".to_string(),
            });
        } else {
            // Check writable by attempting to create a temp file
            let test_file = var_lib_dir.join(".write_test");
            match fs::write(&test_file, b"test") {
                Ok(()) => {
                    let _ = fs::remove_file(&test_file);
                }
                Err(_) => {
                    errors.push(ConfigError {
                        path: var_lib_dir.clone(),
                        message: "Directory is not writable".to_string(),
                    });
                }
            }
        }

        // Parent directories of PID files must exist and be writable
        let pid_files = [self.server_pid_file(), self.client_pid_file()];
        let mut checked_dirs = Vec::new();
        for pid_file in &pid_files {
            if let Some(parent) = pid_file.parent() {
                if checked_dirs.contains(&parent.to_path_buf()) {
                    continue;
                }
                checked_dirs.push(parent.to_path_buf());
                if !parent.exists() {
                    errors.push(ConfigError {
                        path: parent.to_path_buf(),
                        message: "PID file parent directory does not exist".to_string(),
                    });
                } else if !parent.is_dir() {
                    errors.push(ConfigError {
                        path: parent.to_path_buf(),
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
                                path: parent.to_path_buf(),
                                message: "PID file parent directory is not writable".to_string(),
                            });
                        }
                    }
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    } // IMPLEMENT: Need to add other checks as we implement more, such as mTLS.

    /// Create directories that can be auto-created.
    ///
    /// Creates:
    /// - `{base_path}/etc/alias_sync/`
    /// - `{base_path}/var/lib/alias_sync/`
    /// - `{base_path}/var/run/`
    ///
    /// Does NOT create config files or mTLS keys.
    pub fn ensure_directories(&self) -> Result<()> {
        let config_dir = self.config_dir();
        fs::create_dir_all(&config_dir).with_context(|| {
            format!(
                "Failed to create config directory: {}",
                config_dir.display()
            )
        })?;

        let var_lib_dir = self.var_lib_dir();
        fs::create_dir_all(&var_lib_dir).with_context(|| {
            format!(
                "Failed to create var/lib directory: {}",
                var_lib_dir.display()
            )
        })?;

        // var/run directory (parent of PID files)
        let var_run_dir = self.resolve_path("/var/run");
        fs::create_dir_all(&var_run_dir).with_context(|| {
            format!(
                "Failed to create var/run directory: {}",
                var_run_dir.display()
            )
        })?;

        Ok(())
    }

    /// Initialize directory structure under base_path.
    ///
    /// Wipes our directories and creates fresh. Does not wipe var/run since
    /// that's a shared system directory. This is a static method that can be
    /// called before Config is loaded.
    pub fn init_directories(base_path: &Path) -> Result<()> {
        let config_dir = Self::resolve_path_static(base_path, CONFIG_DIR);
        let var_lib_dir = Self::resolve_path_static(base_path, VAR_LIB_DIR);
        let var_run_dir = Self::resolve_path_static(base_path, "/var/run");

        // Remove our directories (ignore errors if doesn't exist)
        let _ = fs::remove_dir_all(&config_dir);
        let _ = fs::remove_dir_all(&var_lib_dir);
        // Don't wipe var_run_dir - it's shared, just ensure it exists

        // Create fresh
        fs::create_dir_all(&config_dir)
            .with_context(|| format!("Failed to create directory: {}", config_dir.display()))?;
        fs::create_dir_all(&var_lib_dir)
            .with_context(|| format!("Failed to create directory: {}", var_lib_dir.display()))?;
        fs::create_dir_all(&var_run_dir)
            .with_context(|| format!("Failed to create directory: {}", var_run_dir.display()))?;

        Ok(())
    }

    /// Create a default config file.
    ///
    /// Called during `--init` after directories have been wiped and recreated.
    /// Default config uses port 8001 and peers with localhost:8002.
    pub fn create_default_config(base_path: &Path) -> Result<()> {
        let config_dir = Self::resolve_path_static(base_path, CONFIG_DIR);
        let config_file = config_dir.join("config.toml");

        let content = "listen_port = 8001\npeer_address = \"localhost:8002\"\n";

        fs::write(&config_file, content)
            .with_context(|| format!("Failed to write config file: {}", config_file.display()))?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_test_config(dir: &Path, listen_port: u16, peer_address: &str) -> Result<()> {
        let config_dir = dir.join("etc/alias_sync");
        fs::create_dir_all(&config_dir)?;
        let config_content = format!(
            "listen_port = {}\npeer_address = \"{}\"\n",
            listen_port, peer_address
        );
        fs::write(config_dir.join("config.toml"), config_content)?;
        Ok(())
    }

    #[test]
    fn test_load_config() -> Result<()> {
        let temp_dir = TempDir::new()?;
        create_test_config(temp_dir.path(), 8001, "localhost:8002")?;

        let config = Config::load(temp_dir.path())?;
        assert_eq!(config.listen_port, 8001);
        assert_eq!(config.peer_address, "localhost:8002");
        Ok(())
    }

    #[test]
    fn test_resolve_path() -> Result<()> {
        let temp_dir = TempDir::new()?;
        create_test_config(temp_dir.path(), 8001, "localhost:8002")?;

        let config = Config::load(temp_dir.path())?;
        let resolved = config.resolve_path("/etc/alias_sync");
        assert_eq!(resolved, temp_dir.path().join("etc/alias_sync"));
        Ok(())
    }

    #[test]
    fn test_accessor_methods() -> Result<()> {
        let temp_dir = TempDir::new()?;
        create_test_config(temp_dir.path(), 8001, "localhost:8002")?;

        let config = Config::load(temp_dir.path())?;

        assert!(config.config_dir().ends_with("etc/alias_sync"));
        assert!(config.var_lib_dir().ends_with("var/lib/alias_sync"));
        assert!(
            config
                .alias_file()
                .ends_with("var/lib/alias_sync/auto_aliases")
        );
        assert!(
            config
                .server_pid_file()
                .to_string_lossy()
                .contains("alias_sync_server.pid")
        );
        assert!(
            config
                .client_pid_file()
                .to_string_lossy()
                .contains("alias_sync_client.pid")
        );
        Ok(())
    }

    #[test]
    fn test_init_directories() -> Result<()> {
        let temp_dir = TempDir::new()?;

        Config::init_directories(temp_dir.path())?;

        assert!(temp_dir.path().join("etc/alias_sync").is_dir());
        assert!(temp_dir.path().join("var/lib/alias_sync").is_dir());
        assert!(temp_dir.path().join("var/run").is_dir());
        Ok(())
    }

    #[test]
    fn test_init_directories_wipes_existing() -> Result<()> {
        let temp_dir = TempDir::new()?;

        // Create some existing structure with a file
        let config_dir = temp_dir.path().join("etc/alias_sync");
        fs::create_dir_all(&config_dir)?;
        fs::write(config_dir.join("old_file.txt"), "old content")?;

        // Re-init should wipe and recreate
        Config::init_directories(temp_dir.path())?;

        // Directory exists but old file is gone
        assert!(temp_dir.path().join("etc/alias_sync").is_dir());
        assert!(!config_dir.join("old_file.txt").exists());
        Ok(())
    }

    #[test]
    fn test_validate_success() -> Result<()> {
        let temp_dir = TempDir::new()?;
        Config::init_directories(temp_dir.path())?;
        create_test_config(temp_dir.path(), 8001, "localhost:8002")?;

        let config = Config::load(temp_dir.path())?;
        assert!(config.validate().is_ok());
        Ok(())
    }

    #[test]
    fn test_validate_missing_directories() -> Result<()> {
        let temp_dir = TempDir::new()?;
        create_test_config(temp_dir.path(), 8001, "localhost:8002")?;
        // Don't create var/lib or var/run directories

        let config = Config::load(temp_dir.path())?;
        let result = config.validate();
        assert!(result.is_err());
        let errors = result.unwrap_err();
        assert!(!errors.is_empty());
        Ok(())
    }
}
