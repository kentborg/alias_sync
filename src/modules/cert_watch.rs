//! Certificate file polling and reload with 5s/30s backoff and never-downgrade policy.
//!
//! Polls `server.key`, `server.crt`, and `peer.crt` for mtime changes.
//! On change, reloads certificate material and swaps TLS configuration
//! via the shared `Arc<RwLock<TlsState>>`.
//!
//! Never-downgrade policy: if a reload fails (e.g., key/cert mismatch
//! during mid-rotation), the previous TLS config is preserved and the
//! poll interval drops to 5s to catch the completion.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use communications::{CertMaterial, TlsState};

use super::constants::{
    CERT_EXPIRY_WARN_DAYS, CERT_POLL_INTERVAL_DEGRADED, CERT_POLL_INTERVAL_HEALTHY, CONFIG_DIR,
    PEER_CERT, SERVER_CERT, SERVER_KEY,
};
use super::runtime_config::resolve_path;

/// Result of a single certificate check cycle.
#[derive(Debug)]
pub enum CertCheckResult {
    /// No mtime changes detected; nothing to do.
    Unchanged,
    /// Certificates reloaded successfully with full TLS (all three files present).
    ReloadedHealthy,
    /// Certificates reloaded in degraded mode (peer.crt missing).
    ReloadedDegraded,
    /// Reload failed; previous TLS config preserved.
    ReloadFailed(String),
}

/// Watches certificate files and reloads TLS state on changes.
pub struct CertWatcher {
    config_dir: PathBuf,
    tls_state: Arc<RwLock<TlsState>>,
    last_mtimes: [Option<SystemTime>; 3],
    poll_interval: Duration,
}

impl CertWatcher {
    /// Create a new certificate watcher.
    ///
    /// - `base_path`: the installation base path (e.g., `/` or a debug filesystem)
    /// - `tls_state`: shared TLS state, also used by `PeerTransport` and `PeerListener`
    pub fn new(base_path: &Path, tls_state: Arc<RwLock<TlsState>>) -> Self {
        let config_dir = resolve_path(base_path, CONFIG_DIR);

        // Determine initial poll interval from current TLS state.
        let poll_interval = match tls_state.read() {
            Ok(guard) => {
                if guard.is_degraded() {
                    CERT_POLL_INTERVAL_DEGRADED
                } else {
                    CERT_POLL_INTERVAL_HEALTHY
                }
            }
            Err(_) => CERT_POLL_INTERVAL_DEGRADED,
        };

        Self {
            config_dir,
            tls_state,
            last_mtimes: [None, None, None],
            poll_interval,
        }
    }

    /// Run the polling loop until shutdown is signaled.
    ///
    /// Sleeps in 1-second increments for shutdown responsiveness.
    pub fn run(&mut self, shutdown: &Arc<AtomicBool>) {
        while !shutdown.load(Ordering::Relaxed) {
            let result = self.check_once();
            match &result {
                CertCheckResult::Unchanged => {}
                CertCheckResult::ReloadedHealthy => {
                    log::info!("TLS certificates reloaded successfully");
                }
                CertCheckResult::ReloadedDegraded => {
                    log::warn!("TLS certificates reloaded in degraded mode (peer cert missing)");
                }
                CertCheckResult::ReloadFailed(err) => {
                    log::error!("TLS certificate reload failed: {err}");
                }
            }

            // Sleep in 1-second increments, checking shutdown between sleeps.
            let total_secs = self.poll_interval.as_secs();
            for _ in 0..total_secs {
                if shutdown.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
    }

    /// Perform a single check cycle.
    ///
    /// Public for testing. Compares file mtimes, and if changed,
    /// reloads certificate material and updates the shared TLS state.
    pub fn check_once(&mut self) -> CertCheckResult {
        let key_path = self.config_dir.join(SERVER_KEY);
        let cert_path = self.config_dir.join(SERVER_CERT);
        let peer_path = self.config_dir.join(PEER_CERT);

        let current_mtimes = [
            file_mtime(&key_path),
            file_mtime(&cert_path),
            file_mtime(&peer_path),
        ];

        if current_mtimes == self.last_mtimes {
            return CertCheckResult::Unchanged;
        }

        // Mtimes changed — attempt reload.
        // Always update last_mtimes so we don't re-attempt on every cycle
        // for the same (possibly broken) file state. If the operator fixes
        // the file, its mtime will change again and trigger a new reload.
        self.last_mtimes = current_mtimes;

        match self.try_reload(&key_path, &cert_path, &peer_path) {
            Ok(result) => result,
            Err(msg) => {
                // Never-downgrade: previous TLS config is preserved.
                // Switch to degraded poll interval to catch fixes quickly.
                self.poll_interval = CERT_POLL_INTERVAL_DEGRADED;
                CertCheckResult::ReloadFailed(msg)
            }
        }
    }

    /// Attempt to reload certificates and update TLS state.
    fn try_reload(
        &mut self,
        key_path: &Path,
        cert_path: &Path,
        peer_path: &Path,
    ) -> Result<CertCheckResult, String> {
        // Read certificate files.
        let key_pem = std::fs::read(key_path)
            .map_err(|e| format!("failed to read {}: {e}", key_path.display()))?;
        let cert_pem = std::fs::read(cert_path)
            .map_err(|e| format!("failed to read {}: {e}", cert_path.display()))?;
        let peer_pem = match std::fs::read(peer_path) {
            Ok(data) => Some(data),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(format!("failed to read {}: {e}", peer_path.display())),
        };

        // Parse certificate material.
        let material = CertMaterial::from_pem(&key_pem, &cert_pem, peer_pem.as_deref())
            .map_err(|e| format!("invalid certificate material: {e}"))?;

        // Check expiry warnings.
        check_expiry_warnings(&material, &self.config_dir);

        // Build new TLS configuration.
        let new_state = TlsState::from_material(&material)
            .map_err(|e| format!("failed to build TLS config: {e}"))?;

        let is_degraded = new_state.is_degraded();

        // Write-lock and replace.
        match self.tls_state.write() {
            Ok(mut guard) => *guard = new_state,
            Err(e) => return Err(format!("TLS state lock poisoned: {e}")),
        }

        // Update poll interval based on new state.
        if is_degraded {
            self.poll_interval = CERT_POLL_INTERVAL_DEGRADED;
            Ok(CertCheckResult::ReloadedDegraded)
        } else {
            self.poll_interval = CERT_POLL_INTERVAL_HEALTHY;
            Ok(CertCheckResult::ReloadedHealthy)
        }
    }
}

// ── Internal helpers ─────────────────────────────────────────────────

/// Get the mtime of a file, or None if the file doesn't exist or can't be stat'd.
fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Log warnings if certificates are expiring within CERT_EXPIRY_WARN_DAYS.
///
/// Includes concrete renewal steps so the message is actionable when
/// an admin sees it in syslog years from now.
fn check_expiry_warnings(material: &CertMaterial, config_dir: &Path) {
    if let Ok(expiry) = material.server_expiry()
        && expiry.days_remaining <= CERT_EXPIRY_WARN_DAYS
    {
        log::warn!(
            "server certificate '{}' expires in {} days ({}). \
             To renew: remove {key} and {cert}, \
             then run `{pkg} setup` to generate replacements. \
             After that, copy the new {cert} to the peer server \
             as its {peer}. \
             The daemon will pick up the new files automatically.",
            expiry.cn,
            expiry.days_remaining,
            expiry.not_after,
            key = config_dir.join(SERVER_KEY).display(),
            cert = config_dir.join(SERVER_CERT).display(),
            peer = PEER_CERT,
            pkg = super::constants::PKG_NAME,
        );
    }

    if let Ok(Some(expiry)) = material.peer_expiry()
        && expiry.days_remaining <= CERT_EXPIRY_WARN_DAYS
    {
        log::warn!(
            "peer certificate '{}' expires in {} days ({}). \
             The peer server's administrator must renew: \
             remove their {key} and {cert}, run `{pkg} setup`, \
             then copy their new {cert} here as {path}. \
             The daemon will pick up the new file automatically.",
            expiry.cn,
            expiry.days_remaining,
            expiry.not_after,
            key = SERVER_KEY,
            cert = SERVER_CERT,
            pkg = super::constants::PKG_NAME,
            path = config_dir.join(PEER_CERT).display(),
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "cert_watch_tests.rs"]
mod tests;
