//! Program name and derived paths.
//!
//! All paths that depend on the program name are defined here, derived from
//! `CARGO_PKG_NAME`. To rename the program, change `name` in `Cargo.toml`.
//!
//! All values are compile-time constants. Use `Path::new(CONST)` or
//! `PathBuf::from(CONST)` when path types are needed.

use std::time::Duration;

/// The program name, from Cargo.toml.
/// E.g., `"alias_sync"`
pub const PKG_NAME: &str = env!("CARGO_PKG_NAME");

/// Directory for persistent state (staged/sent files, alias file).
/// E.g., `"/var/lib/alias_sync"` directory.
pub const VAR_LIB_DIR: &str = concat!("/var/lib/", env!("CARGO_PKG_NAME"));

/// The managed alias file path.
/// E.g., `"/var/lib/alias_sync/auto_aliases"` file.
pub const ALIAS_FILE_PATH: &str = concat!("/var/lib/", env!("CARGO_PKG_NAME"), "/auto_aliases");

/// Directory for configuration and mTLS keys.
/// E.g., `"/etc/alias_sync"` directory
pub const CONFIG_DIR: &str = concat!("/etc/", env!("CARGO_PKG_NAME"));

/// PID file for the daemon.
/// E.g., `"/var/run/alias_sync.pid"` file.
pub(crate) const SERVER_PID_PATH: &str = concat!("/var/run/", env!("CARGO_PKG_NAME"), ".pid");

/// Lock file preventing concurrent sync operations.
/// E.g., `"/var/lib/alias_sync/sync.lock"` file.
pub(crate) const SYNC_LOCK_PATH: &str = concat!("/var/lib/", env!("CARGO_PKG_NAME"), "/sync.lock");

/// TCP connection timeout to peer.
#[allow(dead_code)]
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// Full sync transaction timeout.
#[allow(dead_code)]
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// First retry delay for stale sent files.
#[allow(dead_code)]
pub(crate) const INITIAL_RETRY_INTERVAL: Duration = Duration::from_secs(20);

/// Maximum backoff interval.
#[allow(dead_code)]
pub(crate) const MAX_RETRY_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Local part of the alias-creation e-mail address.
pub const MAKEALIAS_ADDRESS: &str = "makeaddress";

/// Recipient for error notifications.
pub(crate) const ADMIN_ADDRESS: &str = "postmaster";

/// Environment variable name for the base path override.
pub const BASE_PATH_ENV: &str = "ALIAS_SYNC_BASE_PATH";

/// Server private key filename (under CONFIG_DIR).
pub const SERVER_KEY: &str = "server.key";

/// Server certificate filename (under CONFIG_DIR).
pub const SERVER_CERT: &str = "server.crt";

/// Peer certificate filename (under CONFIG_DIR).
pub const PEER_CERT: &str = "peer.crt";

/// Certificate poll interval when degraded (peer.crt missing).
pub(crate) const CERT_POLL_INTERVAL_DEGRADED: Duration = Duration::from_secs(5);

/// Certificate poll interval when fully operational.
pub(crate) const CERT_POLL_INTERVAL_HEALTHY: Duration = Duration::from_secs(30);

/// Warn when a certificate expires within this many days.
pub(crate) const CERT_EXPIRY_WARN_DAYS: i64 = 30;

/// Maximum connection attempts for sync initiator (pipe/new-alias).
#[allow(dead_code)]
pub(crate) const SYNC_CONNECT_ATTEMPTS: u32 = 3;

/// Delay between sync connection retry attempts.
#[allow(dead_code)]
pub(crate) const SYNC_RETRY_DELAY: Duration = Duration::from_secs(2);

/// Debug base path for test instance A (port 8001, peers with B).
#[cfg(debug_assertions)]
pub const DEBUG_BASE_PATH_A: &str = "./data/debug_filesystems/server-a";

/// Debug base path for test instance B (port 8002, peers with A).
#[cfg(debug_assertions)]
pub const DEBUG_BASE_PATH_B: &str = "./data/debug_filesystems/server-b";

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
        assert!(SYNC_LOCK_PATH.contains(PKG_NAME));
    }

    #[test]
    fn timeouts_are_positive() {
        assert!(!CONNECT_TIMEOUT.is_zero());
        assert!(!REQUEST_TIMEOUT.is_zero());
        assert!(!INITIAL_RETRY_INTERVAL.is_zero());
        assert!(!MAX_RETRY_INTERVAL.is_zero());
        assert!(!CERT_POLL_INTERVAL_DEGRADED.is_zero());
        assert!(!CERT_POLL_INTERVAL_HEALTHY.is_zero());
        assert!(!SYNC_RETRY_DELAY.is_zero());
    }

    #[test]
    fn cert_poll_degraded_is_faster() {
        assert!(CERT_POLL_INTERVAL_DEGRADED < CERT_POLL_INTERVAL_HEALTHY);
    }
}
