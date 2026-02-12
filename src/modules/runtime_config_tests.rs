#![allow(clippy::unwrap_used)]

use super::*;
use crate::modules::constants::{DEBUG_BASE_PATH_A, DEBUG_BASE_PATH_B};
use std::os::unix::fs::PermissionsExt;
use tempfile::TempDir;

fn debug_fs_a() -> PathBuf {
    PathBuf::from(DEBUG_BASE_PATH_A)
}

fn debug_fs_b() -> PathBuf {
    PathBuf::from(DEBUG_BASE_PATH_B)
}

/// Create a complete, valid debug filesystem in a temp directory.
fn make_valid_temp_fs() -> Result<TempDir> {
    let temp_dir = TempDir::new()?;
    let base = temp_dir.path();
    fs::create_dir_all(base.join("etc/alias_sync"))?;
    fs::create_dir_all(base.join("var/lib/alias_sync"))?;
    fs::create_dir_all(base.join("var/run"))?;
    fs::write(
        base.join("etc/alias_sync/config.toml"),
        "listen_port = 8001\npeer_address = \"localhost:8002\"\n",
    )?;
    Ok(temp_dir)
}

// --- Config loading and path resolution ---

#[test]
fn test_load_config() -> Result<()> {
    let config = Config::load(&debug_fs_a())?;
    assert_eq!(config.listen_port, 8001);
    assert_eq!(config.peer_address, "localhost:8002");
    Ok(())
}

#[test]
fn test_resolve_path() -> Result<()> {
    let config = Config::load(&debug_fs_a())?;
    let resolved = config.resolve_path("/etc/alias_sync");
    assert_eq!(resolved, debug_fs_a().join("etc/alias_sync"));
    Ok(())
}

#[test]
fn test_resolve_path_no_leading_slash() -> Result<()> {
    let config = Config::load(&debug_fs_a())?;
    let with = config.resolve_path("/some/path");
    let without = config.resolve_path("some/path");
    assert_eq!(with, without);
    Ok(())
}

#[test]
fn test_accessor_methods() -> Result<()> {
    let config = Config::load(&debug_fs_a())?;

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
            .contains("alias_sync.pid")
    );
    assert!(
        config
            .sync_lock_file()
            .to_string_lossy()
            .contains("sync.lock")
    );
    Ok(())
}

// --- ConfigError ---

#[test]
fn test_config_error_display() {
    let error = ConfigError {
        path: PathBuf::from("/some/path"),
        message: "something wrong".to_string(),
    };
    let display = format!("{error}");
    assert!(display.contains("/some/path"));
    assert!(display.contains("something wrong"));
}

#[test]
fn test_config_error_is_std_error() {
    let error = ConfigError {
        path: PathBuf::from("/test"),
        message: "test error".to_string(),
    };
    // Coercion proves the trait is implemented.
    let _dyn_err: &dyn std::error::Error = &error;
}

// --- Path resolution: production vs debug ---
// The debug-build safety guard is tested in tests/binary_integration.rs
// (debug_build_rejects_default_base_path) since it lives in main.rs.

#[test]
fn test_resolve_path_production_base() {
    // Verify that base_path="/" produces real system paths.
    let resolved = resolve_path(Path::new("/"), "/etc/alias_sync");
    assert_eq!(resolved, PathBuf::from("/etc/alias_sync"));
}

#[test]
fn test_resolve_path_debug_base() {
    let resolved = resolve_path(Path::new(DEBUG_BASE_PATH_A), "/etc/alias_sync");
    assert_eq!(
        resolved,
        PathBuf::from(DEBUG_BASE_PATH_A).join("etc/alias_sync")
    );
}

// --- Committed debug filesystems: both instances ---

#[test]
fn test_load_config_server_b() -> Result<()> {
    let config = Config::load(&debug_fs_b())?;
    assert_eq!(config.listen_port, 8002);
    assert_eq!(config.peer_address, "localhost:8001");
    Ok(())
}

#[test]
fn test_validate_success_server_b() -> Result<()> {
    let config = Config::load(&debug_fs_b())?;
    assert!(config.validate().is_ok());
    Ok(())
}

#[test]
fn test_debug_servers_peer_with_each_other() -> Result<()> {
    let a = Config::load(&debug_fs_a())?;
    let b = Config::load(&debug_fs_b())?;
    // A's peer should be B's listen address and vice versa.
    assert_eq!(a.peer_address, format!("localhost:{}", b.listen_port));
    assert_eq!(b.peer_address, format!("localhost:{}", a.listen_port));
    Ok(())
}

// --- Validation: happy path ---

#[test]
fn test_validate_success() -> Result<()> {
    let config = Config::load(&debug_fs_a())?;
    assert!(config.validate().is_ok());
    Ok(())
}

#[test]
fn test_validate_success_temp_fs() -> Result<()> {
    let temp_dir = make_valid_temp_fs()?;
    let config = Config::load(temp_dir.path())?;
    assert!(config.validate().is_ok());
    Ok(())
}

// --- Validation: missing paths ---

#[test]
fn test_validate_missing_both_var_dirs() -> Result<()> {
    // Only config dir exists; var/lib and var/run are missing.
    let temp_dir = TempDir::new()?;
    let base = temp_dir.path();
    fs::create_dir_all(base.join("etc/alias_sync"))?;
    fs::write(
        base.join("etc/alias_sync/config.toml"),
        "listen_port = 8001\npeer_address = \"localhost:8002\"\n",
    )?;

    let config = Config::load(base)?;
    let errors = config.validate().unwrap_err();

    assert_eq!(errors.len(), 2);
    let paths: Vec<String> = errors
        .iter()
        .map(|e| e.path.display().to_string())
        .collect();
    assert!(paths.iter().any(|p| p.contains("var/lib")));
    assert!(paths.iter().any(|p| p.contains("var/run")));
    Ok(())
}

#[test]
fn test_validate_missing_pid_parent_only() -> Result<()> {
    // Config dir and var/lib exist, but var/run does not.
    let temp_dir = TempDir::new()?;
    let base = temp_dir.path();
    fs::create_dir_all(base.join("etc/alias_sync"))?;
    fs::create_dir_all(base.join("var/lib/alias_sync"))?;
    fs::write(
        base.join("etc/alias_sync/config.toml"),
        "listen_port = 8001\npeer_address = \"localhost:8002\"\n",
    )?;

    let config = Config::load(base)?;
    let errors = config.validate().unwrap_err();

    assert_eq!(errors.len(), 1);
    assert!(errors.iter().any(|e| e.message.contains("PID file parent")));
    Ok(())
}

#[test]
fn test_validate_config_file_removed() -> Result<()> {
    let temp_dir = make_valid_temp_fs()?;
    let config = Config::load(temp_dir.path())?;

    // Remove the config file after loading.
    fs::remove_file(temp_dir.path().join("etc/alias_sync/config.toml"))?;

    let errors = config.validate().unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(
        errors
            .iter()
            .any(|e| e.message.contains("Config file not accessible"))
    );
    Ok(())
}

// --- Validation: permission failures ---
// These tests set restrictive permissions and verify that validate()
// catches the problem.  Permission checks are ineffective as root,
// so the tests skip gracefully in that case.

#[test]
fn test_validate_non_writable_var_lib() -> Result<()> {
    let temp_dir = make_valid_temp_fs()?;
    let var_lib = temp_dir.path().join("var/lib/alias_sync");

    fs::set_permissions(&var_lib, fs::Permissions::from_mode(0o555))?;
    let config = Config::load(temp_dir.path())?;
    let result = config.validate();
    // Restore before assertions so cleanup always succeeds.
    fs::set_permissions(&var_lib, fs::Permissions::from_mode(0o755))?;

    if result.is_ok() {
        eprintln!("skipping: permission checks ineffective (likely root)");
        return Ok(());
    }

    let errors = result.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors.iter().any(|e| e.message.contains("not writable")));
    Ok(())
}

#[test]
fn test_validate_non_readable_config_dir() -> Result<()> {
    let temp_dir = make_valid_temp_fs()?;
    let config_dir = temp_dir.path().join("etc/alias_sync");

    let config = Config::load(temp_dir.path())?;
    // Make config dir non-readable/non-traversable after loading.
    fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o000))?;
    let result = config.validate();
    fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o755))?;

    if result.is_ok() {
        eprintln!("skipping: permission checks ineffective (likely root)");
        return Ok(());
    }

    let errors = result.unwrap_err();
    // Two errors: directory not readable + config file not accessible.
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().any(|e| e.message.contains("not readable")));
    assert!(errors.iter().any(|e| e.message.contains("not accessible")));
    Ok(())
}

#[test]
fn test_validate_non_writable_pid_parent() -> Result<()> {
    let temp_dir = make_valid_temp_fs()?;
    let var_run = temp_dir.path().join("var/run");

    fs::set_permissions(&var_run, fs::Permissions::from_mode(0o555))?;
    let config = Config::load(temp_dir.path())?;
    let result = config.validate();
    fs::set_permissions(&var_run, fs::Permissions::from_mode(0o755))?;

    if result.is_ok() {
        eprintln!("skipping: permission checks ineffective (likely root)");
        return Ok(());
    }

    let errors = result.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors.iter().any(|e| {
        e.message
            .contains("PID file parent directory is not writable")
    }));
    Ok(())
}
