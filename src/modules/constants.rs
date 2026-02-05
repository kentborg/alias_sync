//! Program name and derived paths.
//!
//! All paths that depend on the program name are defined here, derived from
//! `CARGO_PKG_NAME`. To rename the program, change `name` in `Cargo.toml`.
//!
//! All values are compile-time constants. Use `Path::new(CONST)` or
//! `PathBuf::from(CONST)` when path types are needed.

/// The program name, from Cargo.toml.
/// E.g., `"alias_sync"`
#[allow(dead_code)]
pub(crate) const PKG_NAME: &str = env!("CARGO_PKG_NAME");

/// Directory for persistent state (staged/sent files, alias file).
/// E.g., `"/var/lib/alias_sync"` directory.
pub(crate) const VAR_LIB_DIR: &str = concat!("/var/lib/", env!("CARGO_PKG_NAME"));

/// The managed alias file path.
/// E.g., `"/var/lib/alias_sync/auto_aliases"` file.
pub(crate) const ALIAS_FILE_PATH: &str =
    concat!("/var/lib/", env!("CARGO_PKG_NAME"), "/auto_aliases");

/// Directory for configuration and mTLS keys.
/// E.g., `"/etc/alias_sync"` directory
pub(crate) const CONFIG_DIR: &str = concat!("/etc/", env!("CARGO_PKG_NAME"));

/// PID file for the daemon server.
/// E.g., `"/var/run/alias_sync_server.pid"` file.
pub(crate) const SERVER_PID_PATH: &str =
    concat!("/var/run/", env!("CARGO_PKG_NAME"), "_server.pid");

/// PID file for the client (ensures single editor).
/// E.g., `"/var/run/alias_sync_client.pid"` file.
pub(crate) const CLIENT_PID_PATH: &str =
    concat!("/var/run/", env!("CARGO_PKG_NAME"), "_client.pid");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkg_name_is_set() {
        assert!(!PKG_NAME.is_empty());
    }

    #[test]
    fn paths_contain_pkg_name() {
        assert!(VAR_LIB_DIR.contains(PKG_NAME));
        assert!(ALIAS_FILE_PATH.contains(PKG_NAME));
        assert!(CONFIG_DIR.contains(PKG_NAME));
        assert!(SERVER_PID_PATH.contains(PKG_NAME));
        assert!(CLIENT_PID_PATH.contains(PKG_NAME));
    }
}
