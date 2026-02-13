//! Integration tests for the alias_sync binary.
//!
//! These tests run the compiled binary as a child process and verify
//! end-to-end behavior that cannot be tested as unit tests.
//!
//! To run these tests with verbose output:
//!
//!    cargo test --test binary_integration -- --nocapture --test-threads=1

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

// ── Binary path helpers ─────────────────────────────────────────────

/// Path to the debug alias_sync binary.
fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_alias_sync")
}

/// Path to the debug mock_commands binary.
fn mock_commands_bin() -> &'static str {
    env!("CARGO_BIN_EXE_mock_commands")
}

/// Path to the debug maintainer_scripts binary.
fn maintainer_scripts_bin() -> &'static str {
    env!("CARGO_BIN_EXE_maintainer_scripts")
}

/// Path to the debug inject_deb_scripts binary.
fn inject_deb_scripts_bin() -> &'static str {
    env!("CARGO_BIN_EXE_inject_deb_scripts")
}

// ── Port allocation ─────────────────────────────────────────────────

/// Find a free TCP port on localhost. Small TOCTOU race is acceptable
/// for tests.
fn find_free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("failed to bind ephemeral port");
    listener.local_addr().unwrap().port()
}

// ── Mock command symlinks ───────────────────────────────────────────

/// Commands that live under usr/sbin/ in the mock filesystem.
const SBIN_COMMANDS: &[&str] = &[
    "sendmail",
    "postalias",
    "postconf",
    "postmap",
    "postfix",
    "adduser",
    "deluser",
    "delgroup",
    "systemctl",
    "ldconfig",
    "start-stop-daemon",
];

/// Commands that live under usr/bin/ in the mock filesystem.
const BIN_COMMANDS: &[&str] = &["getent", "chown", "chmod"];

/// Create mock command symlinks under `base`.
///
/// Creates `usr/sbin/` and `usr/bin/` directories, then symlinks each
/// mock command name to the mock_commands binary. Also creates
/// `var/log/` for mock command logging.
fn create_mock_symlinks(base: &Path) {
    let sbin_dir = base.join("usr/sbin");
    let bin_dir = base.join("usr/bin");
    let log_dir = base.join("var/log");
    fs::create_dir_all(&sbin_dir).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();
    fs::create_dir_all(&log_dir).unwrap();

    let mock_bin = mock_commands_bin();
    for cmd in SBIN_COMMANDS {
        let link = sbin_dir.join(cmd);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(mock_bin, &link).unwrap();
    }
    for cmd in BIN_COMMANDS {
        let link = bin_dir.join(cmd);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(mock_bin, &link).unwrap();
    }
}

// ── Certificate generation ──────────────────────────────────────────

/// Generate two EC P-256 cert/key pairs that trust each other.
///
/// Returns `(key_a_pem, cert_a_pem, key_b_pem, cert_b_pem)`.
/// A's peer cert = B's server cert and vice versa.
fn generate_cert_pair() -> (String, String, String, String) {
    let key_a = rcgen::KeyPair::generate().unwrap();
    let mut params_a = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params_a
        .distinguished_name
        .push(rcgen::DnType::CommonName, "test-server-a");
    let cert_a = params_a.self_signed(&key_a).unwrap();

    let key_b = rcgen::KeyPair::generate().unwrap();
    let mut params_b = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params_b
        .distinguished_name
        .push(rcgen::DnType::CommonName, "test-server-b");
    let cert_b = params_b.self_signed(&key_b).unwrap();

    (
        key_a.serialize_pem(),
        cert_a.pem(),
        key_b.serialize_pem(),
        cert_b.pem(),
    )
}

// ── Server filesystem setup ─────────────────────────────────────────

/// Create a complete mock server filesystem in the given base directory.
///
/// Creates config, certs, alias file, mock symlinks, and mock passwd.
fn setup_server_filesystem(
    base: &Path,
    port: u16,
    peer_port: u16,
    key_pem: &str,
    cert_pem: &str,
    peer_cert_pem: &str,
) {
    let config_dir = base.join("etc/alias_sync");
    let var_lib_dir = base.join("var/lib/alias_sync");
    let postfix_dir = base.join("etc/postfix");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&var_lib_dir).unwrap();
    fs::create_dir_all(&postfix_dir).unwrap();

    // Config.
    let config = format!("listen_port = {port}\npeer_address = \"127.0.0.1:{peer_port}\"\n");
    fs::write(config_dir.join("config.toml"), config).unwrap();

    // Certificates.
    fs::write(config_dir.join("server.key"), key_pem).unwrap();
    fs::write(config_dir.join("server.crt"), cert_pem).unwrap();
    fs::write(config_dir.join("peer.crt"), peer_cert_pem).unwrap();

    // Empty alias file.
    fs::write(var_lib_dir.join("auto_aliases"), "").unwrap();

    // Mock symlinks.
    create_mock_symlinks(base);

    // Empty passwd for mock user commands.
    fs::write(base.join("etc/passwd"), "").unwrap();

    // Mock mail directory (for sendmail captures).
    fs::create_dir_all(var_lib_dir.join("mock_mail")).unwrap();
}

// ── Daemon lifecycle helpers ────────────────────────────────────────

/// Start a daemon process and wait for it to be ready by probing the
/// listen port.
///
/// Returns the child process handle. Use `DaemonGuard` to ensure
/// cleanup on test failure.
fn start_daemon(bin: &str, base: &Path, port: u16) -> Child {
    let mut child = Command::new(bin)
        .arg("--base-path")
        .arg(base)
        .arg("daemon")
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start daemon");

    // Wait for the daemon to accept connections (up to 5 seconds).
    let start = Instant::now();
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    while start.elapsed() < Duration::from_secs(5) {
        // Check the process hasn't exited.
        if let Ok(Some(status)) = child.try_wait() {
            let output = child.wait_with_output().unwrap_or_else(|_| {
                // Process already exited; build a dummy Output.
                std::process::Output {
                    status,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                }
            });
            let stderr = String::from_utf8_lossy(&output.stderr);
            panic!(
                "Daemon exited before accepting connections.\n\
                 Exit status: {status}\nStderr: {stderr}",
            );
        }
        // Try connecting to the listen port.
        if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
            return child;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    // Timed out — kill and collect diagnostics.
    let _ = child.kill();
    let output = child.wait_with_output().expect("failed to collect output");
    let stderr = String::from_utf8_lossy(&output.stderr);
    panic!(
        "Daemon did not start accepting connections within 5 seconds.\n\
         Exit status: {:?}\nStderr: {stderr}",
        output.status
    );
}

/// RAII guard that sends SIGTERM to a daemon on drop.
struct DaemonGuard {
    child: Child,
}

impl DaemonGuard {
    fn new(child: Child) -> Self {
        Self { child }
    }
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        // SAFETY: child.id() is a valid PID of a process we own.
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM);
        }
        // Wait up to 10 seconds for clean exit.
        let start = Instant::now();
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if start.elapsed() > Duration::from_secs(10) {
                        let _ = self.child.kill();
                        let _ = self.child.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(_) => break,
            }
        }
    }
}

/// Wait for a child process with a timeout. Kills and panics on timeout.
fn wait_with_timeout(child: &mut Child, timeout: Duration) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("child did not exit within {timeout:?}");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => panic!("error waiting for child: {e}"),
        }
    }
}

/// Read the mock_commands log file, returning empty string if missing.
fn read_mock_log(base: &Path) -> String {
    let log_path = base.join("var/log/mock_commands.log");
    fs::read_to_string(log_path).unwrap_or_default()
}

// ── Two-server fixture ──────────────────────────────────────────────

/// Bundles two tempdirs, ports, and cert pair for two-server tests.
struct TwoServerFixture {
    dir_a: tempfile::TempDir,
    dir_b: tempfile::TempDir,
    port_a: u16,
    port_b: u16,
}

impl TwoServerFixture {
    fn new() -> Self {
        let port_a = find_free_port();
        let port_b = find_free_port();
        let (key_a, cert_a, key_b, cert_b) = generate_cert_pair();

        let dir_a = tempfile::tempdir().expect("tempdir for server A");
        let dir_b = tempfile::tempdir().expect("tempdir for server B");

        // A's peer cert = B's server cert, and vice versa.
        setup_server_filesystem(dir_a.path(), port_a, port_b, &key_a, &cert_a, &cert_b);
        setup_server_filesystem(dir_b.path(), port_b, port_a, &key_b, &cert_b, &cert_a);

        Self {
            dir_a,
            dir_b,
            port_a,
            port_b,
        }
    }

    fn base_a(&self) -> &Path {
        self.dir_a.path()
    }

    fn base_b(&self) -> &Path {
        self.dir_b.path()
    }
}

// ── Tests ───────────────────────────────────────────────────────────

// ── Debug-build safety guard ────────────────────────────────────────

/// The `#[cfg(debug_assertions)]` safety guard in main.rs exits with an
/// error when `--base-path` defaults to "/" (production path) in a debug
/// build. This prevents accidental operation against real system paths.
#[test]
fn debug_build_rejects_default_base_path() {
    println!("\n=== debug_build_rejects_default_base_path ===");
    println!("  Running binary with no --base-path (should be rejected in debug builds)...");
    // "status" is an arbitrary subcommand; the guard fires before dispatch.
    let output = Command::new(bin_path())
        .arg("status")
        .output()
        .expect("failed to run binary");

    assert!(
        !output.status.success(),
        "debug build with default base_path should fail"
    );
    println!("  Exit status: {} (non-zero as expected)", output.status);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Debug build requires explicit --base-path"),
        "expected safety guard message, got: {stderr}"
    );
    println!("  Stderr contains expected safety guard message");
    println!("  PASSED");
}

// ── Daemon lifecycle ────────────────────────────────────────────────

/// Start the daemon, verify it accepts connections, send SIGTERM, and
/// verify clean shutdown.
#[test]
fn daemon_lifecycle_and_clean_shutdown() {
    println!("\n=== daemon_lifecycle_and_clean_shutdown ===");
    let tmp = tempfile::tempdir().expect("failed to create temp dir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    // Create required directory structure.
    let config_dir = base.join("etc/alias_sync");
    let var_lib_dir = base.join("var/lib/alias_sync");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&var_lib_dir).unwrap();

    let port = find_free_port();
    println!(
        "  Creating config (port {}), self-signed cert, empty alias file...",
        port
    );
    fs::write(
        config_dir.join("config.toml"),
        format!("listen_port = {port}\npeer_address = \"localhost:19999\"\n"),
    )
    .unwrap();

    // Generate self-signed cert for TLS initialization.
    let key_pair = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "test-daemon");
    let cert = params.self_signed(&key_pair).unwrap();
    fs::write(config_dir.join("server.key"), key_pair.serialize_pem()).unwrap();
    fs::write(config_dir.join("server.crt"), cert.pem()).unwrap();

    // Create empty alias file so AliasStorage reads don't fail.
    fs::write(var_lib_dir.join("auto_aliases"), "").unwrap();

    println!("  Starting daemon (no peer cert, degraded mode)...");
    let mut child = start_daemon(bin_path(), base, port);
    println!(
        "  Daemon running (PID {}), accepting connections on port {}",
        child.id(),
        port
    );

    println!("  Sending SIGTERM for graceful shutdown...");
    // SAFETY: child.id() is a valid PID of a process we own.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }

    // The daemon sleeps in 1-second increments before checking the
    // shutdown flag, so it should notice within ~1 second. Allow 10
    // seconds total for thread joining.
    let status = wait_with_timeout(&mut child, Duration::from_secs(10));
    assert!(
        status.success(),
        "daemon should exit 0 after SIGTERM, got: {status}"
    );

    println!("  Daemon exited with status: {status}");
    println!("  PASSED");
}

// ── Setup subcommand ────────────────────────────────────────────────

/// Run `setup` against a bare tempdir, verify it creates all expected
/// files. Then run again to verify idempotency (certs preserved).
#[test]
fn setup_subcommand_creates_filesystem() {
    println!("\n=== setup_subcommand_creates_filesystem ===");
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    // Only create mock symlinks — no config, certs, or alias file.
    create_mock_symlinks(base);
    println!("  Created mock command symlinks (postalias, sendmail, etc.)");

    println!("  Running 'setup --listen-port 9001 --peer-address peer.example.com:9002'...");
    // Run setup with explicit port and peer address (non-interactive).
    let output = Command::new(bin_path())
        .args([
            "--base-path",
            base.to_str().unwrap(),
            "setup",
            "--listen-port",
            "9001",
            "--peer-address",
            "peer.example.com:9002",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("failed to run setup");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "setup should exit 0, got {:?}\nstderr: {stderr}",
        output.status
    );

    println!("  Setup exited successfully");
    println!("  Verifying created files...");
    // Verify created files.
    let config_file = base.join("etc/alias_sync/config.toml");
    let key_file = base.join("etc/alias_sync/server.key");
    let cert_file = base.join("etc/alias_sync/server.crt");
    let alias_file = base.join("var/lib/alias_sync/auto_aliases");
    let alias_db = base.join("var/lib/alias_sync/auto_aliases.db");

    assert!(config_file.exists(), "config.toml should exist");
    assert!(key_file.exists(), "server.key should exist");
    assert!(cert_file.exists(), "server.crt should exist");
    assert!(alias_file.exists(), "auto_aliases should exist");
    assert!(
        alias_db.exists(),
        "auto_aliases.db should exist (postalias ran)"
    );

    println!(
        "  All expected files exist: config.toml, server.key, server.crt, auto_aliases, auto_aliases.db"
    );
    // Verify config content.
    let config = fs::read_to_string(&config_file).unwrap();
    assert!(
        config.contains("listen_port = 9001"),
        "config should contain listen_port = 9001, got: {config}"
    );
    assert!(
        config.contains("peer_address = \"peer.example.com:9002\""),
        "config should contain peer_address, got: {config}"
    );

    // Verify key is valid PEM.
    let key_content = fs::read_to_string(&key_file).unwrap();
    assert!(
        key_content.contains("BEGIN PRIVATE KEY"),
        "server.key should be PEM-encoded"
    );

    // Verify postalias ran via mock log.
    let log = read_mock_log(base);
    assert!(
        log.contains("postalias"),
        "mock log should show postalias invocation, got: {log}"
    );

    println!("  Config contains correct listen_port and peer_address");
    println!("  Server key is valid PEM, mock log shows postalias ran");

    // ── Idempotency: run setup again, verify certs unchanged ────
    println!("  Running setup again with different args (idempotency check)...");

    let key_before = fs::read_to_string(&key_file).unwrap();
    let config_before = fs::read_to_string(&config_file).unwrap();

    let output2 = Command::new(bin_path())
        .args([
            "--base-path",
            base.to_str().unwrap(),
            "setup",
            "--listen-port",
            "9999",
            "--peer-address",
            "other:9999",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("failed to run setup (second time)");

    assert!(output2.status.success(), "second setup should also exit 0");

    let key_after = fs::read_to_string(&key_file).unwrap();
    let config_after = fs::read_to_string(&config_file).unwrap();

    assert_eq!(
        key_before, key_after,
        "server.key should be preserved on second setup"
    );
    assert_eq!(
        config_before, config_after,
        "config.toml should be preserved on second setup"
    );
    println!("  server.key and config.toml unchanged on second run (idempotent)");
    println!("  PASSED");
}

// ── Status subcommand ───────────────────────────────────────────────

/// Start daemon A, run status from B, verify healthy connection.
#[test]
fn status_with_running_daemon() {
    println!("\n=== status_with_running_daemon ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  Starting daemon on server A (port {})...", fixture.port_a);
    let _guard = DaemonGuard::new(start_daemon(bin_path(), fixture.base_a(), fixture.port_a));
    println!("  Daemon A running");

    println!("  Running 'status' from server B (peers with A)...");
    // Run status from B (which peers with A).
    let output = Command::new(bin_path())
        .args(["--base-path", fixture.base_b().to_str().unwrap(), "status"])
        .output()
        .expect("failed to run status");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "status should exit 0\nstdout: {stdout}\nstderr: {stderr}"
    );

    // Status output should report peer connectivity.
    assert!(
        stdout.contains("Peer: ok"),
        "status should show peer as ok\nstdout: {stdout}"
    );

    println!("  Status shows 'Peer: ok' (TLS connection succeeded)");
    // Both alias files are empty, so fingerprints should match.
    assert!(
        stdout.contains("Consistency: ok"),
        "status should show matching fingerprints\nstdout: {stdout}"
    );
    println!("  Status shows 'Consistency: ok' (fingerprints match, both empty)");
    println!("  PASSED");
}

// ── New-alias subcommand ────────────────────────────────────────────

/// Start daemon A, create alias from B, verify it appears on both sides.
#[test]
fn new_alias_full_sync() {
    println!("\n=== new_alias_full_sync ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  Starting daemon on server A (port {})...", fixture.port_a);
    let _guard = DaemonGuard::new(start_daemon(bin_path(), fixture.base_a(), fixture.port_a));
    println!("  Daemon A running");

    // Show alias files before.
    let before_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    let before_a =
        fs::read_to_string(fixture.base_a().join("var/lib/alias_sync/auto_aliases")).unwrap();
    println!(
        "  Server A auto_aliases BEFORE: {:?}",
        if before_a.is_empty() {
            "(empty)"
        } else {
            &before_a
        }
    );
    println!(
        "  Server B auto_aliases BEFORE: {:?}",
        if before_b.is_empty() {
            "(empty)"
        } else {
            &before_b
        }
    );

    println!(
        "  Running 'new-alias testalias user@example.com Integration test alias' from server B..."
    );
    // Create alias from server B.
    let output = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "new-alias",
            "testalias",
            "user@example.com",
            "Integration",
            "test",
            "alias",
        ])
        .output()
        .expect("failed to run new-alias");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "new-alias should exit 0\nstdout: {stdout}\nstderr: {stderr}"
    );
    println!("  new-alias exited successfully");

    println!("  Checking alias file on server B (initiator)...");
    // Verify alias file on B (the initiator).
    let aliases_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_b.contains("testalias"),
        "alias should appear on server B\ncontent: {aliases_b}"
    );
    assert!(
        aliases_b.contains("user@example.com"),
        "destination should appear on server B\ncontent: {aliases_b}"
    );

    println!("  Server B auto_aliases AFTER:\n{aliases_b}");
    // Verify alias file on A (the responder/daemon).
    let aliases_a =
        fs::read_to_string(fixture.base_a().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_a.contains("testalias"),
        "alias should appear on server A\ncontent: {aliases_a}"
    );

    println!("  Server A auto_aliases AFTER:\n{aliases_a}");
    println!("  Checking postalias ran on both servers...");
    // Verify postalias ran on B (check .db file or mock log).
    let db_b = fixture.base_b().join("var/lib/alias_sync/auto_aliases.db");
    assert!(
        db_b.exists(),
        "postalias should have created .db on server B"
    );

    // Verify postalias ran on A (daemon side).
    let db_a = fixture.base_a().join("var/lib/alias_sync/auto_aliases.db");
    assert!(
        db_a.exists(),
        "postalias should have created .db on server A"
    );

    // Verify mock log on B shows postalias.
    let log_b = read_mock_log(fixture.base_b());
    assert!(
        log_b.contains("postalias"),
        "mock log on B should show postalias\nlog: {log_b}"
    );
    println!("  postalias .db files created on both servers, mock log confirms");
    println!("  PASSED");
}

/// Create an alias, then try to create the same alias again — should fail.
#[test]
fn new_alias_conflict_detection() {
    println!("\n=== new_alias_conflict_detection ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  Starting daemon on server A (port {})...", fixture.port_a);
    let _guard = DaemonGuard::new(start_daemon(bin_path(), fixture.base_a(), fixture.port_a));
    println!("  Daemon A running");

    println!("  Creating first alias 'conflictalias' -> 'user@example.com'...");
    // First alias creation should succeed.
    let output1 = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "new-alias",
            "conflictalias",
            "user@example.com",
            "First",
            "version",
        ])
        .output()
        .expect("failed to run first new-alias");

    assert!(
        output1.status.success(),
        "first new-alias should succeed: {:?}\nstderr: {}",
        output1.status,
        String::from_utf8_lossy(&output1.stderr)
    );

    println!("  First creation succeeded");
    // Verify the alias exists.
    let aliases =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases.contains("conflictalias"),
        "alias should exist after first creation"
    );

    println!("  Alias 'conflictalias' verified in file");
    println!("  Creating duplicate alias 'conflictalias' -> 'other@example.com' (should fail)...");
    // Second alias creation (same name) should fail.
    let output2 = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "new-alias",
            "conflictalias",
            "other@example.com",
            "Second",
            "version",
        ])
        .output()
        .expect("failed to run second new-alias");

    assert!(
        !output2.status.success(),
        "second new-alias with same name should fail"
    );
    println!(
        "  Second creation failed as expected (exit {})",
        output2.status
    );

    let stderr2 = String::from_utf8_lossy(&output2.stderr);
    assert!(
        stderr2.contains("already exists"),
        "error should mention 'already exists'\nstderr: {stderr2}"
    );

    // Verify original destination is preserved.
    let aliases_after =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_after.contains("user@example.com"),
        "original destination should be preserved"
    );
    assert!(
        !aliases_after.contains("other@example.com"),
        "conflicting destination should NOT appear"
    );
    println!("  Error message says 'already exists', original destination preserved");
    println!("  PASSED");
}

/// Try to create an alias when the peer daemon is NOT running. Should fail
/// without writing anything locally (both-or-neither guarantee).
#[test]
#[ignore]
fn new_alias_peer_unreachable() {
    println!("\n=== new_alias_peer_unreachable ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  NOT starting daemon on server A (peer will be unreachable)");

    // Show alias file before (should be empty).
    let before_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    println!(
        "  Server B auto_aliases BEFORE: {:?}",
        if before_b.is_empty() {
            "(empty)"
        } else {
            &before_b
        }
    );

    println!("  Running 'new-alias unreachable user@example.com Test alias' from server B...");
    println!("  (This will retry 3 times at 2-second intervals, ~6 seconds total)");
    // Try to create an alias from server B. The peer (A) is not running.
    let output = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "new-alias",
            "unreachable",
            "user@example.com",
            "Test",
            "alias",
        ])
        .env("ALIAS_SYNC_BASE_PATH", fixture.base_b())
        .output()
        .expect("failed to run new-alias");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    println!("  new-alias exited with status: {}", output.status);
    println!("  stdout: {}", stdout);
    println!("  stderr: {}", stderr);

    // Check what was actually written before asserting
    let after_b_temp =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    println!("  Server B auto_aliases AFTER command: {:?}", after_b_temp);

    // Check for transaction files
    let var_lib_b = fixture.base_b().join("var/lib/alias_sync");
    if let Ok(entries) = fs::read_dir(&var_lib_b) {
        println!("  Files in var/lib/alias_sync:");
        for entry in entries.filter_map(|e| e.ok()) {
            println!("    - {}", entry.file_name().to_string_lossy());
        }
    }

    assert!(
        !output.status.success(),
        "new-alias should fail when peer is unreachable\nstdout: {stdout}\nstderr: {stderr}"
    );

    println!("  Command failed as expected (non-zero exit)");
    println!("  Checking stderr for unreachability message...");
    // Stderr should mention connection failure or peer unreachable.
    assert!(
        stderr.to_lowercase().contains("unreachable")
            || stderr.to_lowercase().contains("connection")
            || stderr.to_lowercase().contains("failed"),
        "stderr should mention peer unreachability or connection failure\nstderr: {stderr}"
    );

    println!("  Stderr mentions unreachability/connection failure");
    println!("  Verifying both-or-neither guarantee: alias NOT written locally...");
    // Verify alias file on B is still empty (both-or-neither guarantee).
    let after_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        after_b.is_empty(),
        "alias file should remain empty when peer unreachable (both-or-neither)\ncontent: {after_b}"
    );

    println!("  Server B auto_aliases AFTER: (empty) — both-or-neither guarantee preserved!");
    println!("  PASSED");
}

// ── Pipe subcommand ─────────────────────────────────────────────────

/// Pipe an e-mail, verify alias created on both sides, confirmation sent.
#[test]
fn pipe_subcommand_full_email_sync() {
    println!("\n=== pipe_subcommand_full_email_sync ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  Starting daemon on server A (port {})...", fixture.port_a);
    let _guard = DaemonGuard::new(start_daemon(bin_path(), fixture.base_a(), fixture.port_a));
    println!("  Daemon A running");

    println!(
        "  Composing RFC 5322 e-mail (Subject: pipealias, Body: 'A test description for pipe')..."
    );
    // Compose a minimal RFC 5322 e-mail.
    let email = b"From: user@example.com\r\n\
                  Subject: pipealias\r\n\
                  Content-Type: text/plain\r\n\
                  \r\n\
                  A test description for pipe\r\n";

    println!(
        "  Running 'pipe --sasl-user user@example.com --recipient user@example.com' on server B..."
    );
    // Run pipe on server B. The SASL user must match the recipient
    // for validate_pipe_auth to pass.
    let mut child = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "pipe",
            "--sasl-user",
            "user@example.com",
            "--sender",
            "user@example.com",
            "--recipient",
            "user@example.com",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start pipe");

    // Write the e-mail to stdin and close the pipe.
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(email).unwrap();
    drop(stdin);

    let output = child.wait_with_output().expect("failed to wait for pipe");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success(),
        "pipe should exit 0\nstderr: {stderr}"
    );
    println!("  Pipe exited successfully");

    println!("  Checking alias file on server B (initiator)...");
    // Verify alias on B (initiator).
    let aliases_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_b.contains("pipealias"),
        "alias should appear on server B\ncontent: {aliases_b}"
    );

    println!("  Server B: alias 'pipealias' present");
    println!("  Checking alias file on server A (responder/daemon)...");
    // Verify alias on A (responder/daemon).
    let aliases_a =
        fs::read_to_string(fixture.base_a().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_a.contains("pipealias"),
        "alias should appear on server A\ncontent: {aliases_a}"
    );

    println!("  Server A: alias 'pipealias' present (sync worked!)");
    println!("  Checking for confirmation e-mail (captured by mock sendmail)...");
    // Verify confirmation e-mail was sent (captured by mock sendmail).
    let mock_mail_dir = fixture.base_b().join("var/lib/alias_sync/mock_mail");
    let mail_files: Vec<_> = fs::read_dir(&mock_mail_dir)
        .expect("mock_mail dir should exist")
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .map(|ext| ext == "eml")
                .unwrap_or(false)
        })
        .collect();

    assert!(
        !mail_files.is_empty(),
        "at least one .eml file should exist (confirmation e-mail)"
    );

    // The confirmation should mention the alias name.
    let first_eml = fs::read_to_string(mail_files[0].path()).unwrap();
    assert!(
        first_eml.contains("pipealias"),
        "confirmation e-mail should mention the alias\ncontent: {first_eml}"
    );

    println!("  Confirmation e-mail found, mentions 'pipealias'");
    // Verify mock log on B shows sendmail was invoked.
    let log_b = read_mock_log(fixture.base_b());
    assert!(
        log_b.contains("sendmail"),
        "mock log on B should show sendmail invocation\nlog: {log_b}"
    );
    println!("  Mock log confirms sendmail was invoked");
    println!("  PASSED");
}

/// Pipe with empty SASL user — should silently drop (exit 0, no alias).
#[test]
fn pipe_unauthenticated_silent_drop() {
    println!("\n=== pipe_unauthenticated_silent_drop ===");
    // Single server: auth check fires before sync, no daemon needed.
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    let port = find_free_port();
    let (key, cert, _, peer_cert) = generate_cert_pair();
    setup_server_filesystem(base, port, 19999, &key, &cert, &peer_cert);
    println!("  Single-server filesystem (no daemon needed, auth check fires first)");

    println!("  Running 'pipe --sasl-user \"\" ...' (empty SASL user = unauthenticated)...");
    // Run pipe with empty SASL user and null stdin.
    let output = Command::new(bin_path())
        .args([
            "--base-path",
            base.to_str().unwrap(),
            "pipe",
            "--sasl-user",
            "",
            "--sender",
            "user@example.com",
            "--recipient",
            "user@example.com",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("failed to run pipe");

    assert!(
        output.status.success(),
        "unauthenticated pipe should exit 0 (silent drop), got: {:?}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    println!("  Pipe exited 0 (silent drop, not an error to Postfix)");
    // Alias file should be unchanged (empty).
    let aliases = fs::read_to_string(base.join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases.is_empty(),
        "alias file should be unchanged (empty)\ncontent: {aliases}"
    );

    // No mail in mock_mail/ (no error or confirmation email sent).
    let mock_mail_dir = base.join("var/lib/alias_sync/mock_mail");
    if mock_mail_dir.exists() {
        let mail_count = fs::read_dir(&mock_mail_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .map(|ext| ext == "eml")
                    .unwrap_or(false)
            })
            .count();
        assert_eq!(
            mail_count, 0,
            "no e-mails should be sent for unauthenticated drop"
        );
    }
    println!("  Alias file unchanged (empty), no e-mails sent");
    println!("  PASSED");
}

/// Pipe with SASL user that doesn't match recipient — should exit EX_NOPERM (77).
#[test]
#[ignore]
fn pipe_sasl_user_mismatch_rejected() {
    println!("\n=== pipe_sasl_user_mismatch_rejected ===");
    let fixture = TwoServerFixture::new();
    println!(
        "  Two-server fixture: ports {}/{}, mutual TLS certs generated",
        fixture.port_a, fixture.port_b
    );
    println!("  Starting daemon on server A (port {})...", fixture.port_a);
    let _guard = DaemonGuard::new(start_daemon(bin_path(), fixture.base_a(), fixture.port_a));
    println!("  Daemon A running");

    println!("  Composing RFC 5322 e-mail (Subject: mismatchalias, Body: 'Test description')...");
    // Compose a minimal RFC 5322 e-mail.
    let email = b"From: user@example.com\r\n\
                  Subject: mismatchalias\r\n\
                  Content-Type: text/plain\r\n\
                  \r\n\
                  Test description\r\n";

    println!(
        "  Running 'pipe --sasl-user other@example.com --recipient user@example.com' on server B..."
    );
    println!("  SASL user (other@example.com) does NOT match recipient (user@example.com)");
    // Run pipe on server B with mismatched SASL user and recipient.
    // This is a DestinationMismatch error — unlike empty SASL (silent drop),
    // a non-empty but wrong SASL user exits with EX_NOPERM (77) so Postfix bounces.
    let mut child = Command::new(bin_path())
        .args([
            "--base-path",
            fixture.base_b().to_str().unwrap(),
            "pipe",
            "--sasl-user",
            "other@example.com",
            "--sender",
            "user@example.com",
            "--recipient",
            "user@example.com",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start pipe");

    // Write the e-mail to stdin and close the pipe.
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(email).unwrap();
    drop(stdin);

    let output = child.wait_with_output().expect("failed to wait for pipe");
    let stderr = String::from_utf8_lossy(&output.stderr);

    // DestinationMismatch exits with EX_NOPERM (77), not silent drop.
    assert_eq!(
        output.status.code(),
        Some(77),
        "pipe with SASL mismatch should exit 77 (EX_NOPERM), got: {:?}\nstderr: {stderr}",
        output.status
    );
    assert!(
        stderr.contains("not authorized"),
        "stderr should mention authorization failure\nstderr: {stderr}"
    );

    println!("  Pipe exited 77 (EX_NOPERM) with auth error on stderr");
    println!("  Checking alias file on server B (should be unchanged/empty)...");
    // Alias file should be unchanged (empty).
    let aliases_b =
        fs::read_to_string(fixture.base_b().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_b.is_empty(),
        "alias file should be unchanged (empty, no sync attempted)\ncontent: {aliases_b}"
    );

    println!("  Server B alias file unchanged (empty)");
    println!("  Checking server A alias file (should also be empty, no sync occurred)...");
    // Alias file on A should also be empty (no sync occurred).
    let aliases_a =
        fs::read_to_string(fixture.base_a().join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_a.is_empty(),
        "alias file on A should be unchanged (empty, no sync)\ncontent: {aliases_a}"
    );

    println!("  Server A alias file unchanged (empty)");
    println!("  PASSED");
}

// ── Maintainer scripts ──────────────────────────────────────────────

/// Run postinst configure (first install), prerm, and postrm purge
/// against a mock filesystem. Verify files are created, service is
/// stopped/disabled, then everything is cleaned up.
#[test]
fn maintainer_scripts_postinst_prerm_and_postrm() {
    println!("\n=== maintainer_scripts_postinst_prerm_and_postrm ===");
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    println!("  Setting up mock filesystem (symlinks, passwd, postinst/prerm/postrm links)...");
    // Create mock symlinks and empty passwd.
    create_mock_symlinks(base);
    fs::create_dir_all(base.join("etc")).unwrap();
    fs::write(base.join("etc/passwd"), "").unwrap();
    fs::create_dir_all(base.join("etc/postfix")).unwrap();
    fs::create_dir_all(base.join("var/lib/alias_sync/mock_mail")).unwrap();

    // Symlink alias_sync binary into the mock filesystem so postinst
    // can find it (it uses resolve_path(base, "/usr/sbin/alias_sync")).
    let alias_sync_link = base.join("usr/sbin/alias_sync");
    let _ = fs::remove_file(&alias_sync_link);
    std::os::unix::fs::symlink(bin_path(), &alias_sync_link).unwrap();

    // Create postinst, prerm, and postrm symlinks to the maintainer_scripts binary.
    let postinst_link = base.join("postinst");
    let prerm_link = base.join("prerm");
    let postrm_link = base.join("postrm");
    std::os::unix::fs::symlink(maintainer_scripts_bin(), &postinst_link).unwrap();
    std::os::unix::fs::symlink(maintainer_scripts_bin(), &prerm_link).unwrap();
    std::os::unix::fs::symlink(maintainer_scripts_bin(), &postrm_link).unwrap();

    // ── Phase 1: postinst configure ──────────────────────────────
    println!(
        "  Phase 1: Running 'postinst configure' (DPKG_ROOT={})...",
        base.display()
    );

    let output = Command::new(&postinst_link)
        .arg("configure")
        .env("DPKG_ROOT", base)
        .env("LISTEN_PORT", "9001")
        .env("PEER_ADDRESS", "peer.example.com:9002")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run postinst");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "postinst configure should exit 0\nstderr: {stderr}"
    );

    println!("  postinst exited successfully");
    println!("  Verifying postinst created expected files...");
    // Config and certs should exist.
    assert!(
        base.join("etc/alias_sync/config.toml").exists(),
        "config.toml should exist after postinst"
    );
    assert!(
        base.join("etc/alias_sync/server.key").exists(),
        "server.key should exist after postinst"
    );
    assert!(
        base.join("etc/alias_sync/server.crt").exists(),
        "server.crt should exist after postinst"
    );

    // Alias file should exist.
    assert!(
        base.join("var/lib/alias_sync/auto_aliases").exists(),
        "auto_aliases should exist after postinst"
    );

    // Verify config content.
    let config = fs::read_to_string(base.join("etc/alias_sync/config.toml")).unwrap();
    assert!(
        config.contains("listen_port = 9001"),
        "config should contain listen_port = 9001\ncontent: {config}"
    );

    println!("  config.toml, server.key, server.crt, auto_aliases all exist");
    println!("  Config contains listen_port = 9001");
    println!(
        "  Checking mock log for expected commands (getent/adduser, systemctl, chown/chmod)..."
    );
    // Verify mock log shows expected commands.
    let log = read_mock_log(base);
    assert!(
        log.contains("getent") || log.contains("adduser"),
        "mock log should show user creation commands\nlog: {log}"
    );
    assert!(
        log.contains("systemctl"),
        "mock log should show systemctl invocation\nlog: {log}"
    );
    assert!(
        log.contains("chown") || log.contains("chmod"),
        "mock log should show ownership commands\nlog: {log}"
    );

    println!("  Mock log confirms: user creation, systemctl, ownership commands ran");

    // ── Phase 2: prerm remove ────────────────────────────────────
    println!("  Phase 2: Running 'prerm remove' (service should stop and disable)...");

    let output_prerm = Command::new(&prerm_link)
        .arg("remove")
        .env("DPKG_ROOT", base)
        .env("LISTEN_PORT", "9001")
        .env("PEER_ADDRESS", "peer.example.com:9002")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run prerm");

    let stderr_prerm = String::from_utf8_lossy(&output_prerm.stderr);
    assert!(
        output_prerm.status.success(),
        "prerm remove should exit 0\nstderr: {stderr_prerm}"
    );

    println!("  prerm exited successfully");
    println!("  Checking mock log for systemctl stop and disable commands...");
    // Verify systemctl stop and disable commands.
    let log_prerm = read_mock_log(base);
    assert!(
        log_prerm.contains("systemctl") && log_prerm.contains("stop"),
        "mock log should show 'systemctl stop'\nlog: {log_prerm}"
    );
    assert!(
        log_prerm.contains("systemctl") && log_prerm.contains("disable"),
        "mock log should show 'systemctl disable'\nlog: {log_prerm}"
    );
    println!("  Mock log confirms: systemctl stop and disable ran");

    // ── Phase 3: postrm purge ────────────────────────────────────
    println!("  Phase 3: Running 'postrm purge' (simulating dpkg --purge)...");

    let output_postrm = Command::new(&postrm_link)
        .arg("purge")
        .env("DPKG_ROOT", base)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run postrm");

    let stderr_postrm = String::from_utf8_lossy(&output_postrm.stderr);
    assert!(
        output_postrm.status.success(),
        "postrm purge should exit 0\nstderr: {stderr_postrm}"
    );

    println!("  postrm purge exited successfully");
    println!("  Verifying purge removed files...");
    // Config and certs should be removed.
    assert!(
        !base.join("etc/alias_sync/config.toml").exists(),
        "config.toml should be removed after purge"
    );
    assert!(
        !base.join("etc/alias_sync/server.key").exists(),
        "server.key should be removed after purge"
    );

    // Alias file should be removed.
    assert!(
        !base.join("var/lib/alias_sync/auto_aliases").exists(),
        "auto_aliases should be removed after purge"
    );

    println!("  config.toml, server.key, auto_aliases all removed");
    // Mock log should show deluser (user removal).
    let log_postrm = read_mock_log(base);
    assert!(
        log_postrm.contains("deluser"),
        "mock log should show deluser after purge\nlog: {log_postrm}"
    );
    println!("  Mock log confirms deluser ran (user cleaned up)");
    println!("  PASSED");
}

/// Test the postinst upgrade path: verify it preserves config, certs, and aliases
/// while running systemctl daemon-reload and restart.
#[test]
fn maintainer_scripts_upgrade_preserves_state() {
    println!("\n=== maintainer_scripts_upgrade_preserves_state ===");
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    println!("  Setting up mock filesystem (symlinks, passwd, postinst link)...");
    // Create mock symlinks and empty passwd.
    create_mock_symlinks(base);
    fs::create_dir_all(base.join("etc")).unwrap();
    fs::write(base.join("etc/passwd"), "").unwrap();
    fs::create_dir_all(base.join("etc/postfix")).unwrap();
    fs::create_dir_all(base.join("var/lib/alias_sync/mock_mail")).unwrap();

    // Symlink alias_sync binary into the mock filesystem so postinst
    // can find it (it uses resolve_path(base, "/usr/sbin/alias_sync")).
    let alias_sync_link = base.join("usr/sbin/alias_sync");
    let _ = fs::remove_file(&alias_sync_link);
    std::os::unix::fs::symlink(bin_path(), &alias_sync_link).unwrap();

    // Create postinst symlink to the maintainer_scripts binary.
    let postinst_link = base.join("postinst");
    std::os::unix::fs::symlink(maintainer_scripts_bin(), &postinst_link).unwrap();

    // ── Phase 1: First install (set up the baseline) ────────────────
    println!(
        "  Phase 1: Running 'postinst configure' (first install, DPKG_ROOT={})...",
        base.display()
    );

    let output = Command::new(&postinst_link)
        .arg("configure")
        .env("DPKG_ROOT", base)
        .env("LISTEN_PORT", "9001")
        .env("PEER_ADDRESS", "peer.example.com:9002")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run postinst");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "postinst configure (first install) should exit 0\nstderr: {stderr}"
    );

    println!("  postinst (first install) exited successfully");
    println!("  Verifying postinst created expected files...");
    // Config and certs should exist.
    assert!(
        base.join("etc/alias_sync/config.toml").exists(),
        "config.toml should exist after first install"
    );
    assert!(
        base.join("etc/alias_sync/server.key").exists(),
        "server.key should exist after first install"
    );
    assert!(
        base.join("etc/alias_sync/server.crt").exists(),
        "server.crt should exist after first install"
    );
    assert!(
        base.join("var/lib/alias_sync/auto_aliases").exists(),
        "auto_aliases should exist after first install"
    );
    println!("  config.toml, server.key, server.crt, auto_aliases all exist");

    // ── Phase 2: Simulate existing state ─────────────────────────────
    println!("  Phase 2: Simulating existing server state (adding alias to file)...");
    // Write an alias into the alias file to simulate a server that's been running.
    fs::write(
        base.join("var/lib/alias_sync/auto_aliases"),
        "# alias_sync auto-generated aliases — 2026-01-15 Test alias — \nexistingalias: user@example.com\n"
    )
    .unwrap();
    println!("  Added 'existingalias' to auto_aliases");

    // Save the cert and config content to verify they're preserved.
    let key_before = fs::read_to_string(base.join("etc/alias_sync/server.key")).unwrap();
    let config_before = fs::read_to_string(base.join("etc/alias_sync/config.toml")).unwrap();
    println!("  Saved server.key and config.toml content for comparison");

    // ── Phase 3: Clear the mock log ──────────────────────────────────
    println!("  Phase 3: Clearing mock log (so we can verify only upgrade commands)...");
    let _ = fs::write(base.join("var/log/mock_commands.log"), "");
    println!("  Mock log cleared");

    // ── Phase 4: Run postinst upgrade ────────────────────────────────
    println!("  Phase 4: Running 'postinst configure 0.1.0' (upgrade path)...");

    let output_upgrade = Command::new(&postinst_link)
        .arg("configure")
        .arg("0.1.0") // Non-empty old-version triggers upgrade path
        .env("DPKG_ROOT", base)
        .env("LISTEN_PORT", "9001")
        .env("PEER_ADDRESS", "peer.example.com:9002")
        .stdin(Stdio::null())
        .output()
        .expect("failed to run postinst upgrade");

    let stderr_upgrade = String::from_utf8_lossy(&output_upgrade.stderr);
    assert!(
        output_upgrade.status.success(),
        "postinst configure 0.1.0 (upgrade) should exit 0\nstderr: {stderr_upgrade}"
    );
    println!("  postinst (upgrade) exited successfully");

    // ── Phase 5: Verify upgrade behavior ─────────────────────────────
    println!("  Phase 5: Verifying upgrade preserved state and ran correct commands...");

    // 1. Config preserved
    let config_after = fs::read_to_string(base.join("etc/alias_sync/config.toml")).unwrap();
    assert_eq!(
        config_before, config_after,
        "config.toml should be unchanged after upgrade"
    );
    println!("  Config preserved");

    // 2. Certs preserved
    let key_after = fs::read_to_string(base.join("etc/alias_sync/server.key")).unwrap();
    assert_eq!(
        key_before, key_after,
        "server.key should be unchanged after upgrade"
    );
    println!("  Certs preserved");

    // 3. Aliases preserved
    let aliases_after = fs::read_to_string(base.join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_after.contains("existingalias"),
        "auto_aliases should still contain 'existingalias'\ncontent: {aliases_after}"
    );
    println!("  Aliases preserved");

    // 4. Mock log shows upgrade commands
    let log = read_mock_log(base);
    assert!(
        log.contains("systemctl") && log.contains("daemon-reload"),
        "mock log should show 'systemctl daemon-reload'\nlog: {log}"
    );
    assert!(
        log.contains("systemctl") && log.contains("restart"),
        "mock log should show 'systemctl restart'\nlog: {log}"
    );
    println!("  Mock log confirms: systemctl daemon-reload and restart ran");

    // 5. Mock log does NOT show first-install commands
    assert!(
        !log.contains("adduser"),
        "mock log should NOT show 'adduser' during upgrade (user already exists)\nlog: {log}"
    );
    println!("  Mock log confirms: no user creation during upgrade");

    println!("  PASSED");
}

// ── Inject deb scripts ──────────────────────────────────────────────

/// Build a synthetic .deb, invoke inject_deb_scripts binary, verify it injects scripts.
#[test]
fn inject_deb_scripts_binary_invocation() {
    println!("\n=== inject_deb_scripts_binary_invocation ===");
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    println!(
        "  Building synthetic .deb file (ar archive with debian-binary + control.tar.xz + data.tar.xz)..."
    );
    // Build synthetic .deb file.
    let deb_path = base.join("alias-sync_0.1.0_amd64.deb");

    // Create control.tar.xz.
    let mut control_tar_data = Vec::new();
    {
        let mut tar = tar::Builder::new(&mut control_tar_data);
        let control_content = b"Package: alias-sync\nVersion: 0.1.0\nArchitecture: amd64\n";
        let mut header = tar::Header::new_gnu();
        header.set_path("./control").unwrap();
        header.set_size(control_content.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, &control_content[..]).unwrap();
        tar.finish().unwrap();
    }
    let mut control_tar_xz = Vec::new();
    {
        let mut encoder = xz2::write::XzEncoder::new(&mut control_tar_xz, 6);
        encoder.write_all(&control_tar_data).unwrap();
        encoder.finish().unwrap();
    }

    // Create data.tar.xz (empty).
    let mut data_tar_data = Vec::new();
    {
        let mut tar = tar::Builder::new(&mut data_tar_data);
        tar.finish().unwrap();
    }
    let mut data_tar_xz = Vec::new();
    {
        let mut encoder = xz2::write::XzEncoder::new(&mut data_tar_xz, 6);
        encoder.write_all(&data_tar_data).unwrap();
        encoder.finish().unwrap();
    }

    // Build ar archive.
    {
        let deb_file = fs::File::create(&deb_path).unwrap();
        let mut ar = ar::Builder::new(deb_file);

        let debian_binary = b"2.0\n";
        let mut header = ar::Header::new(b"debian-binary".to_vec(), debian_binary.len() as u64);
        header.set_mode(0o644);
        ar.append(&header, &debian_binary[..]).unwrap();

        let mut header = ar::Header::new(b"control.tar.xz".to_vec(), control_tar_xz.len() as u64);
        header.set_mode(0o644);
        ar.append(&header, &control_tar_xz[..]).unwrap();

        let mut header = ar::Header::new(b"data.tar.xz".to_vec(), data_tar_xz.len() as u64);
        header.set_mode(0o644);
        ar.append(&header, &data_tar_xz[..]).unwrap();
    }

    println!("  Created synthetic .deb: {}", deb_path.display());

    // Create fake maintainer_scripts binary.
    let scripts_path = base.join("maintainer_scripts");
    fs::write(&scripts_path, b"fake-maintainer-scripts-binary").unwrap();
    println!("  Created fake maintainer_scripts binary");

    println!("  Running inject_deb_scripts...");
    // Run inject_deb_scripts.
    let output = Command::new(inject_deb_scripts_bin())
        .arg(base)
        .arg(&scripts_path)
        .output()
        .expect("failed to run inject_deb_scripts");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "inject_deb_scripts should exit 0\nstderr: {stderr}"
    );

    println!("  inject_deb_scripts exited successfully");
    println!("  Parsing modified .deb file...");
    // Read back the modified .deb.
    let deb_data = fs::read(&deb_path).expect("failed to read modified .deb");
    let mut cursor = Cursor::new(&deb_data);
    let mut archive = ar::Archive::new(&mut cursor);

    let mut found_control = false;

    while let Some(entry_result) = archive.next_entry() {
        let mut entry = entry_result.expect("failed to read ar entry");
        let name = String::from_utf8_lossy(entry.header().identifier()).to_string();
        if name.starts_with("control.tar") {
            found_control = true;
            println!("  Found control.tar.xz, decompressing...");
            // Read and decompress control archive.
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            let mut decompressed = Vec::new();
            let mut decoder = xz2::read::XzDecoder::new(&data[..]);
            decoder.read_to_end(&mut decompressed).unwrap();

            // Check tar entries.
            let mut tar = tar::Archive::new(Cursor::new(&decompressed));
            let mut found_scripts = [false, false, false]; // postinst, prerm, postrm
            let script_names = ["./postinst", "./prerm", "./postrm"];
            for tar_entry in tar.entries().unwrap() {
                let mut tar_entry = tar_entry.unwrap();
                let mode = tar_entry.header().mode().unwrap() & 0o777;
                let path = tar_entry.path().unwrap().to_string_lossy().to_string();
                let normalized = if path.starts_with("./") {
                    path
                } else {
                    format!("./{path}")
                };
                for (i, name) in script_names.iter().enumerate() {
                    if normalized == *name {
                        found_scripts[i] = true;
                        println!("    Found maintainer script: {name}");
                        assert_eq!(mode, 0o755, "maintainer script {name} should be mode 755");
                        // Verify it contains the fake binary content.
                        let mut content = Vec::new();
                        tar_entry.read_to_end(&mut content).unwrap();
                        assert_eq!(
                            content, b"fake-maintainer-scripts-binary",
                            "maintainer script {name} should contain fake binary"
                        );
                    }
                }
            }
            for (i, name) in script_names.iter().enumerate() {
                assert!(found_scripts[i], "missing maintainer script: {name}");
            }
            println!("  All 3 maintainer scripts present with mode 755 and correct content");
        }
    }

    assert!(found_control, "missing control.tar.xz member");
    println!("  PASSED");
}

/// Full pipeline: cargo deb --no-build → inject_deb_scripts → verify .deb contents.
/// Run via `just test-deb` (which builds release first) or as part of `just ci`.
#[test]
fn full_deb_build_pipeline() {
    println!("\n=== full_deb_build_pipeline ===");

    // 1. Check that target/release/alias_sync exists.
    // `just ci` and `just test-deb` run build-release first, so this
    // should always be present. If someone runs `cargo test` directly
    // without building release, give a clear message.
    let release_bin = Path::new("target/release/alias_sync");
    if !release_bin.exists() {
        panic!(
            "Release binary not found at target/release/alias_sync.\n\
             Run 'just ci' or 'just build-release' first."
        );
    }

    // 2. Check cargo-deb is installed.
    let cargo_deb_check = Command::new("cargo").args(["deb", "--version"]).output();
    if cargo_deb_check.is_err() || !cargo_deb_check.unwrap().status.success() {
        panic!(
            "cargo-deb not installed.\n\
             Run 'cargo install cargo-deb' first."
        );
    }

    // 3. Run cargo deb --no-build.
    println!("  Running 'cargo deb --no-build'...");
    let deb_output = Command::new("cargo")
        .args(["deb", "--no-build"])
        .output()
        .expect("failed to run cargo deb");
    assert!(
        deb_output.status.success(),
        "cargo deb --no-build failed:\n{}",
        String::from_utf8_lossy(&deb_output.stderr)
    );
    // cargo deb prints the path to the .deb on stdout.
    let deb_path_str = String::from_utf8_lossy(&deb_output.stdout)
        .trim()
        .to_string();
    let deb_path = Path::new(&deb_path_str);
    println!("  Built .deb: {}", deb_path.display());

    // 4. Run inject_deb_scripts.
    let deb_dir = deb_path.parent().expect("deb should have parent dir");
    let maintainer_bin = Path::new("target/release/maintainer_scripts");
    assert!(
        maintainer_bin.exists(),
        "maintainer_scripts binary not found in target/release/"
    );
    println!("  Running inject_deb_scripts...");
    let inject_output = Command::new(inject_deb_scripts_bin())
        .arg(deb_dir)
        .arg(maintainer_bin)
        .output()
        .expect("failed to run inject_deb_scripts");
    assert!(
        inject_output.status.success(),
        "inject_deb_scripts failed:\n{}",
        String::from_utf8_lossy(&inject_output.stderr)
    );

    // 5. Verify the .deb contents.
    println!("  Verifying .deb contents...");
    let deb_data = fs::read(deb_path).expect("failed to read modified .deb");
    let mut cursor = Cursor::new(&deb_data);
    let mut archive = ar::Archive::new(&mut cursor);

    let mut found_debian_binary = false;
    let mut found_control = false;
    let mut found_data = false;

    while let Some(entry_result) = archive.next_entry() {
        let mut entry = entry_result.expect("failed to read ar entry");
        let name = String::from_utf8_lossy(entry.header().identifier()).to_string();
        match name.as_str() {
            "debian-binary" => found_debian_binary = true,
            n if n.starts_with("control.tar") => {
                found_control = true;
                // Read and decompress control archive.
                let mut data = Vec::new();
                entry.read_to_end(&mut data).unwrap();
                let mut decompressed = Vec::new();
                let mut decoder = xz2::read::XzDecoder::new(&data[..]);
                decoder.read_to_end(&mut decompressed).unwrap();

                // Check tar entries.
                let mut tar = tar::Archive::new(Cursor::new(&decompressed));
                let mut found_scripts = [false, false, false]; // postinst, prerm, postrm
                let script_names = ["./postinst", "./prerm", "./postrm"];
                for tar_entry in tar.entries().unwrap() {
                    let tar_entry = tar_entry.unwrap();
                    let mode = tar_entry.header().mode().unwrap() & 0o777;
                    // Read the path from raw header bytes, not path(),
                    // because the tar crate's path() strips "./" — and
                    // dpkg requires it. This test must catch a missing
                    // prefix here, not on a server 3,000 miles away.
                    let raw_name = tar_entry.header().as_old().name;
                    let raw_path = std::str::from_utf8(
                        &raw_name[..raw_name
                            .iter()
                            .position(|&b| b == 0)
                            .unwrap_or(raw_name.len())],
                    )
                    .unwrap_or("");
                    for (i, name) in script_names.iter().enumerate() {
                        if raw_path == *name {
                            found_scripts[i] = true;
                            assert_eq!(mode, 0o755, "maintainer script {name} should be mode 755");
                        }
                    }
                }
                for (i, name) in script_names.iter().enumerate() {
                    assert!(found_scripts[i], "missing maintainer script: {name}");
                }
                println!("  Control archive: all 3 maintainer scripts present with mode 755");
            }
            n if n.starts_with("data.tar") => {
                found_data = true;
            }
            _ => {}
        }
    }

    assert!(found_debian_binary, "missing debian-binary member");
    assert!(found_control, "missing control.tar.xz member");
    assert!(found_data, "missing data.tar.xz member");

    println!("  .deb structure verified: debian-binary + control.tar.xz + data.tar.xz");
    println!("  PASSED");
}

// ── dpkg --root integration test ────────────────────────────────────

/// Install and purge the .deb via dpkg --root, verifying the full
/// dpkg lifecycle: file extraction, postinst configure, prerm remove,
/// postrm purge.
#[test]
fn dpkg_install_and_purge() {
    println!("\n=== dpkg_install_and_purge ===");

    // ── Prerequisites ────────────────────────────────────────────────
    println!("  Checking prerequisites...");

    // Check that the .deb exists (built by `just test-deb` or `just ci`).
    let deb_dir = Path::new("target/debian");
    let deb_path = match alias_sync::modules::deb_inject::find_deb(deb_dir) {
        Ok(path) => path,
        Err(_) => {
            panic!(
                "No .deb found in {}.\n\
                 Run 'just build-deb' or 'just deb-arm64' first.",
                deb_dir.display()
            );
        }
    };
    println!("  Found .deb: {}", deb_path.display());

    // Check that fakeroot is available.
    let fakeroot_check = Command::new("fakeroot")
        .arg("--version")
        .output()
        .expect("failed to check fakeroot");
    if !fakeroot_check.status.success() {
        panic!("fakeroot not installed. Install with: sudo apt install fakeroot");
    }
    println!("  fakeroot is available");

    // ── Setup ────────────────────────────────────────────────────────
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path();
    println!("  Tempdir: {}", base.display());

    println!("  Creating dpkg admin structure...");
    // Create dpkg admin structure.
    fs::create_dir_all(base.join("var/lib/dpkg/info")).unwrap();
    fs::create_dir_all(base.join("var/lib/dpkg/updates")).unwrap();
    fs::create_dir_all(base.join("var/lib/dpkg/triggers")).unwrap();
    fs::write(base.join("var/lib/dpkg/status"), "").unwrap();
    fs::write(base.join("var/lib/dpkg/available"), "").unwrap();

    // Create mock command symlinks.
    create_mock_symlinks(base);
    println!("  Created mock command symlinks");

    // Create etc/passwd (needed by mock getent).
    fs::create_dir_all(base.join("etc")).unwrap();
    fs::write(base.join("etc/passwd"), "").unwrap();
    println!("  Created etc/passwd");

    // Create etc/postfix/ (needed by postinst).
    fs::create_dir_all(base.join("etc/postfix")).unwrap();
    println!("  Created etc/postfix/");

    // Create var/lib/alias_sync/mock_mail/ (needed by mock sendmail).
    fs::create_dir_all(base.join("var/lib/alias_sync/mock_mail")).unwrap();
    println!("  Created var/lib/alias_sync/mock_mail/");

    // ── Phase 1: Install ─────────────────────────────────────────────
    println!("  Phase 1: Installing .deb via dpkg --root...");

    // dpkg expects ldconfig and start-stop-daemon in PATH (host environment).
    // Prepend the mock usr/sbin to PATH so dpkg finds them.
    // Also set ALIAS_SYNC_BASE_PATH so mock commands work when invoked.
    let original_path = std::env::var("PATH").unwrap_or_default();
    let mock_sbin = base.join("usr/sbin");
    let mock_bin = base.join("usr/bin");
    let new_path = format!(
        "{}:{}:{}",
        mock_sbin.display(),
        mock_bin.display(),
        original_path
    );

    let install_output = Command::new("fakeroot")
        .args([
            "dpkg",
            &format!("--root={}", base.display()),
            "--install",
            "--force-depends",
            "--force-architecture",
            "--force-script-chrootless",
            deb_path.to_str().unwrap(),
        ])
        .env("LISTEN_PORT", "9001")
        .env("PEER_ADDRESS", "peer.example.com:9002")
        .env("PATH", &new_path)
        .env("ALIAS_SYNC_BASE_PATH", base)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run dpkg install");

    let install_stdout = String::from_utf8_lossy(&install_output.stdout);
    let install_stderr = String::from_utf8_lossy(&install_output.stderr);

    if !install_output.status.success() {
        println!("  dpkg install failed!");
        println!("  stdout: {install_stdout}");
        println!("  stderr: {install_stderr}");
    }

    assert!(
        install_output.status.success(),
        "dpkg install should exit 0\nstdout: {install_stdout}\nstderr: {install_stderr}"
    );
    println!("  dpkg install exited successfully");

    // ── Phase 1 verification ─────────────────────────────────────────
    println!("  Verifying installed files...");

    // Binary extracted.
    assert!(
        base.join("usr/sbin/alias_sync").exists(),
        "alias_sync binary should be extracted"
    );
    println!("    Binary: usr/sbin/alias_sync");

    // Systemd service extracted.
    assert!(
        base.join("lib/systemd/system/alias_sync.service").exists(),
        "systemd service should be extracted"
    );
    println!("    Systemd service: lib/systemd/system/alias_sync.service");

    // Config created by postinst.
    let config_path = base.join("etc/alias_sync/config.toml");
    assert!(
        config_path.exists(),
        "config.toml should exist after postinst"
    );
    println!("    Config: etc/alias_sync/config.toml");

    // Config contains correct values.
    let config = fs::read_to_string(&config_path).unwrap();
    assert!(
        config.contains("listen_port = 9001"),
        "config should contain listen_port = 9001, got: {config}"
    );
    assert!(
        config.contains("peer_address"),
        "config should contain peer_address, got: {config}"
    );
    println!("      Config contains listen_port = 9001 and peer_address");

    // Certs generated.
    assert!(
        base.join("etc/alias_sync/server.key").exists(),
        "server.key should exist after postinst"
    );
    assert!(
        base.join("etc/alias_sync/server.crt").exists(),
        "server.crt should exist after postinst"
    );
    println!("    Certs: etc/alias_sync/server.key and server.crt");

    // Alias file created.
    assert!(
        base.join("var/lib/alias_sync/auto_aliases").exists(),
        "auto_aliases should exist after postinst"
    );
    println!("    Alias file: var/lib/alias_sync/auto_aliases");

    // Mock log shows expected commands.
    let log = read_mock_log(base);
    assert!(
        log.contains("getent") || log.contains("adduser"),
        "mock log should show user creation commands\nlog: {log}"
    );
    assert!(
        log.contains("systemctl"),
        "mock log should show systemctl invocation\nlog: {log}"
    );
    assert!(
        log.contains("chown") || log.contains("chmod"),
        "mock log should show ownership commands\nlog: {log}"
    );
    println!("    Mock log shows: user creation, systemctl, ownership commands");

    // ── Phase 2: Purge ───────────────────────────────────────────────
    println!("  Phase 2: Purging package via dpkg --purge...");
    let purge_output = Command::new("fakeroot")
        .args([
            "dpkg",
            &format!("--root={}", base.display()),
            "--purge",
            "--force-depends",
            "--force-architecture",
            "--force-script-chrootless",
            "alias-sync",
        ])
        .env("PATH", &new_path)
        .env("ALIAS_SYNC_BASE_PATH", base)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run dpkg purge");

    let purge_stdout = String::from_utf8_lossy(&purge_output.stdout);
    let purge_stderr = String::from_utf8_lossy(&purge_output.stderr);

    if !purge_output.status.success() {
        println!("  dpkg purge failed!");
        println!("  stdout: {purge_stdout}");
        println!("  stderr: {purge_stderr}");
    }

    assert!(
        purge_output.status.success(),
        "dpkg purge should exit 0\nstdout: {purge_stdout}\nstderr: {purge_stderr}"
    );
    println!("  dpkg purge exited successfully");

    // ── Phase 2 verification ─────────────────────────────────────────
    println!("  Verifying files were removed...");

    // Config removed.
    assert!(
        !config_path.exists(),
        "config.toml should be removed after purge"
    );
    println!("    Config removed: etc/alias_sync/config.toml");

    // Key removed.
    assert!(
        !base.join("etc/alias_sync/server.key").exists(),
        "server.key should be removed after purge"
    );
    println!("    Key removed: etc/alias_sync/server.key");

    // Alias file removed.
    assert!(
        !base.join("var/lib/alias_sync/auto_aliases").exists(),
        "auto_aliases should be removed after purge"
    );
    println!("    Alias file removed: var/lib/alias_sync/auto_aliases");

    // Mock log shows deluser.
    let log_purge = read_mock_log(base);
    assert!(
        log_purge.contains("deluser"),
        "mock log should show deluser after purge\nlog: {log_purge}"
    );
    println!("    Mock log confirms deluser ran (user cleaned up)");

    println!("  PASSED");
}

// ── Dual-daemon lifecycle helpers ───────────────────────────────────

/// Install a .deb via dpkg --root, creating all required dpkg admin
/// structure. Returns after successful installation.
fn install_server_via_dpkg(base: &Path, deb_path: &Path, port: u16, peer_addr: &str) {
    // Create dpkg admin structure.
    fs::create_dir_all(base.join("var/lib/dpkg/info")).unwrap();
    fs::create_dir_all(base.join("var/lib/dpkg/updates")).unwrap();
    fs::create_dir_all(base.join("var/lib/dpkg/triggers")).unwrap();
    fs::write(base.join("var/lib/dpkg/status"), "").unwrap();
    fs::write(base.join("var/lib/dpkg/available"), "").unwrap();

    // Create mock command symlinks.
    create_mock_symlinks(base);

    // Create etc/passwd (needed by mock getent).
    fs::create_dir_all(base.join("etc")).unwrap();
    fs::write(base.join("etc/passwd"), "").unwrap();

    // Create etc/postfix/ (needed by postinst).
    fs::create_dir_all(base.join("etc/postfix")).unwrap();

    // Create var/lib/alias_sync/mock_mail/ (needed by mock sendmail).
    fs::create_dir_all(base.join("var/lib/alias_sync/mock_mail")).unwrap();

    // Build PATH with mock commands prepended.
    let original_path = std::env::var("PATH").unwrap_or_default();
    let mock_sbin = base.join("usr/sbin");
    let mock_bin = base.join("usr/bin");
    let new_path = format!(
        "{}:{}:{}",
        mock_sbin.display(),
        mock_bin.display(),
        original_path
    );

    // Install via dpkg --root.
    let install_output = Command::new("fakeroot")
        .args([
            "dpkg",
            &format!("--root={}", base.display()),
            "--install",
            "--force-depends",
            "--force-architecture",
            "--force-script-chrootless",
            deb_path.to_str().unwrap(),
        ])
        .env("LISTEN_PORT", port.to_string())
        .env("PEER_ADDRESS", peer_addr)
        .env("PATH", &new_path)
        .env("ALIAS_SYNC_BASE_PATH", base)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run dpkg install");

    if !install_output.status.success() {
        let stdout = String::from_utf8_lossy(&install_output.stdout);
        let stderr = String::from_utf8_lossy(&install_output.stderr);
        panic!("dpkg install failed:\nstdout: {stdout}\nstderr: {stderr}");
    }
}

/// Run new-alias command via the debug binary with --base-path.
fn run_new_alias(
    bin: &str,
    base: &Path,
    alias: &str,
    destination: &str,
    description: &str,
) -> std::process::Output {
    Command::new(bin)
        .args([
            "--base-path",
            base.to_str().unwrap(),
            "new-alias",
            alias,
            destination,
            description,
        ])
        .output()
        .expect("failed to run new-alias")
}

// ── Dual-daemon lifecycle test ──────────────────────────────────────

/// Implementation of dual-daemon lifecycle test: install two .deb packages
/// via dpkg, start both daemons in degraded mode, exchange certificates,
/// verify connectivity, create aliases at realistic and rapid-fire rates,
/// verify error handling, and confirm final consistency.
fn dual_daemon_lifecycle_impl(bin: &str, deb_dir: &Path) {
    // ── Phase 1: Install two servers via dpkg ────────────────────────
    println!("Phase 1: Installing .deb packages via dpkg...");

    // Check prerequisites: .deb exists.
    let deb_path = match alias_sync::modules::deb_inject::find_deb(deb_dir) {
        Ok(path) => path,
        Err(_) => {
            panic!(
                "No .deb found in {}.\n\
                 Run 'just build-deb' or 'just deb-arm64' first.",
                deb_dir.display()
            );
        }
    };
    println!("  Found .deb: {}", deb_path.display());

    // Check fakeroot available.
    let fakeroot_check = Command::new("fakeroot")
        .arg("--version")
        .output()
        .expect("failed to check fakeroot");
    if !fakeroot_check.status.success() {
        panic!("fakeroot not installed. Install with: sudo apt install fakeroot");
    }

    // Allocate two ports.
    let port_a = find_free_port();
    let port_b = find_free_port();

    // Create two tempdirs.
    let tmp_a = tempfile::tempdir().expect("tempdir for server A");
    let tmp_b = tempfile::tempdir().expect("tempdir for server B");
    let base_a = tmp_a.path();
    let base_b = tmp_b.path();

    // Install server A (peers with B's port).
    install_server_via_dpkg(base_a, &deb_path, port_a, &format!("127.0.0.1:{}", port_b));
    println!("  Server A installed (port {})", port_a);

    // Verify server A installation.
    assert!(
        base_a.join("etc/alias_sync/config.toml").exists(),
        "Server A: config.toml should exist"
    );
    assert!(
        base_a.join("etc/alias_sync/server.key").exists(),
        "Server A: server.key should exist"
    );
    assert!(
        base_a.join("etc/alias_sync/server.crt").exists(),
        "Server A: server.crt should exist"
    );
    assert!(
        base_a.join("var/lib/alias_sync/auto_aliases").exists(),
        "Server A: auto_aliases should exist"
    );

    // Pre-populate server A's alias file with realistic test data.
    let seed_content = alias_file::test_fixtures::generate_test_alias_file(42);
    let alias_file_a = base_a.join("var/lib/alias_sync/auto_aliases");
    fs::write(&alias_file_a, &seed_content).expect("write seed aliases to server A");
    println!(
        "  Pre-populated server A alias file ({} bytes, {} lines)",
        seed_content.len(),
        seed_content.lines().count()
    );

    // Install server B (peers with A's port).
    install_server_via_dpkg(base_b, &deb_path, port_b, &format!("127.0.0.1:{}", port_a));
    println!("  Server B installed (port {})", port_b);

    // Pre-populate server B with the same seed content (servers start consistent).
    let alias_file_b = base_b.join("var/lib/alias_sync/auto_aliases");
    fs::write(&alias_file_b, &seed_content).expect("write seed aliases to server B");
    println!(
        "  Pre-populated server B alias file ({} bytes)",
        seed_content.len()
    );

    // Verify server B installation.
    assert!(
        base_b.join("etc/alias_sync/config.toml").exists(),
        "Server B: config.toml should exist"
    );
    assert!(
        base_b.join("etc/alias_sync/server.key").exists(),
        "Server B: server.key should exist"
    );
    assert!(
        base_b.join("etc/alias_sync/server.crt").exists(),
        "Server B: server.crt should exist"
    );
    assert!(
        base_b.join("var/lib/alias_sync/auto_aliases").exists(),
        "Server B: auto_aliases should exist"
    );

    // ── Phase 2: Start both daemons (degraded mode) ──────────────────
    println!("\nPhase 2: Starting daemons in degraded mode (no peer.crt yet)...");

    let _guard_a = DaemonGuard::new(start_daemon(bin, base_a, port_a));
    println!("  Daemon A running (port {})", port_a);

    let _guard_b = DaemonGuard::new(start_daemon(bin, base_b, port_b));
    println!("  Daemon B running (port {})", port_b);

    println!("  Both daemons in degraded mode — cert-watch polling every 5s");

    // ── Phase 3: Exchange certificates ────────────────────────────────
    println!("\nPhase 3: Exchanging certificates (simulating out-of-band transfer)...");

    fs::copy(
        base_a.join("etc/alias_sync/server.crt"),
        base_b.join("etc/alias_sync/peer.crt"),
    )
    .unwrap();
    println!("  Copied A's server.crt → B's peer.crt");

    fs::copy(
        base_b.join("etc/alias_sync/server.crt"),
        base_a.join("etc/alias_sync/peer.crt"),
    )
    .unwrap();
    println!("  Copied B's server.crt → A's peer.crt");

    // Wait for cert-watch to detect.
    print!("  Waiting for cert-watch to detect new certificates");
    for _ in 0..6 {
        std::thread::sleep(Duration::from_secs(1));
        print!(".");
        std::io::stdout().flush().unwrap();
    }
    println!(" done");

    // ── Phase 4: Verify connectivity ──────────────────────────────────
    println!("\nPhase 4: Verifying peer connectivity...");

    let status_a = Command::new(bin)
        .args(["--base-path", base_a.to_str().unwrap(), "status"])
        .output()
        .expect("failed to run status on A");

    let stdout_a = String::from_utf8_lossy(&status_a.stdout);
    assert!(
        status_a.status.success()
            && stdout_a.contains("Peer: ok")
            && stdout_a.contains("Consistency: ok"),
        "Server A status should show Peer: ok and Consistency: ok\nstdout: {stdout_a}"
    );
    println!("  Server A: Peer ok, Consistency ok");

    let status_b = Command::new(bin)
        .args(["--base-path", base_b.to_str().unwrap(), "status"])
        .output()
        .expect("failed to run status on B");

    let stdout_b = String::from_utf8_lossy(&status_b.stdout);
    assert!(
        status_b.status.success()
            && stdout_b.contains("Peer: ok")
            && stdout_b.contains("Consistency: ok"),
        "Server B status should show Peer: ok and Consistency: ok\nstdout: {stdout_b}"
    );
    println!("  Server B: Peer ok, Consistency ok");

    // ── Phase 5: Realistic-rate transactions (B→A) ────────────────────
    println!("\nPhase 5: Creating aliases at realistic rate (B→A)...");

    let output1 = run_new_alias(
        bin,
        base_b,
        "testalias1",
        "user1@example.com",
        "First test alias",
    );
    assert!(
        output1.status.success(),
        "testalias1 creation should succeed: {:?}\nstderr: {}",
        output1.status,
        String::from_utf8_lossy(&output1.stderr)
    );
    println!("  Created testalias1 → user1@example.com");

    std::thread::sleep(Duration::from_secs(1));

    let output2 = run_new_alias(
        bin,
        base_b,
        "testalias2",
        "user2@example.com",
        "Second test alias",
    );
    assert!(
        output2.status.success(),
        "testalias2 creation should succeed: {:?}\nstderr: {}",
        output2.status,
        String::from_utf8_lossy(&output2.stderr)
    );
    println!("  Created testalias2 → user2@example.com");

    // Verify both aliases appear on both servers.
    let aliases_b = fs::read_to_string(base_b.join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_b.contains("testalias1") && aliases_b.contains("testalias2"),
        "Server B should have both test aliases\ncontent: {aliases_b}"
    );

    let aliases_a = fs::read_to_string(base_a.join("var/lib/alias_sync/auto_aliases")).unwrap();
    assert!(
        aliases_a.contains("testalias1") && aliases_a.contains("testalias2"),
        "Server A should have both test aliases\ncontent: {aliases_a}"
    );

    // Verify .db files exist.
    assert!(
        base_a.join("var/lib/alias_sync/auto_aliases.db").exists(),
        "Server A: .db file should exist"
    );
    assert!(
        base_b.join("var/lib/alias_sync/auto_aliases.db").exists(),
        "Server B: .db file should exist"
    );

    println!("  Server A auto_aliases:\n{}", aliases_a);
    println!("  Server B auto_aliases:\n{}", aliases_b);

    // ── Phase 6: Rapid-fire transactions (A→B) ────────────────────────
    println!("\nPhase 6: Rapid-fire alias creation (A→B, 100ms between)...");

    for i in 1..=5 {
        let output = run_new_alias(
            bin,
            base_a,
            &format!("rapid{}", i),
            &format!("rapid{}@example.com", i),
            &format!("Rapid test {}", i),
        );
        assert!(
            output.status.success(),
            "rapid{} creation should succeed: {:?}\nstderr: {}",
            i,
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        println!("  Created rapid{}", i);
        std::thread::sleep(Duration::from_millis(100));
    }

    // Verify all 5 rapid aliases appear on both servers.
    let aliases_a_rapid =
        fs::read_to_string(base_a.join("var/lib/alias_sync/auto_aliases")).unwrap();
    let aliases_b_rapid =
        fs::read_to_string(base_b.join("var/lib/alias_sync/auto_aliases")).unwrap();

    for i in 1..=5 {
        assert!(
            aliases_a_rapid.contains(&format!("rapid{}", i)),
            "Server A should have rapid{}\ncontent: {aliases_a_rapid}",
            i
        );
        assert!(
            aliases_b_rapid.contains(&format!("rapid{}", i)),
            "Server B should have rapid{}\ncontent: {aliases_b_rapid}",
            i
        );
    }

    // Count total aliases (lines containing ':').
    let count_a = aliases_a_rapid.lines().filter(|l| l.contains(':')).count();
    let count_b = aliases_b_rapid.lines().filter(|l| l.contains(':')).count();

    println!(
        "  All 5 rapid aliases synced. Total: {} on A, {} on B",
        count_a, count_b
    );

    // ── Phase 7: Error cases ──────────────────────────────────────────
    println!("\nPhase 7: Error cases...");

    let duplicate = run_new_alias(
        bin,
        base_b,
        "testalias1",
        "other@example.com",
        "Duplicate test",
    );
    assert!(
        !duplicate.status.success(),
        "Duplicate alias creation should fail"
    );

    let stderr_dup = String::from_utf8_lossy(&duplicate.stderr);
    assert!(
        stderr_dup.contains("already exists"),
        "Error should mention 'already exists'\nstderr: {stderr_dup}"
    );
    println!("  Duplicate alias correctly rejected: 'already exists'");

    // ── Phase 8: Final consistency check ──────────────────────────────
    println!("\nPhase 8: Final consistency check...");

    let final_status_a = Command::new(bin)
        .args(["--base-path", base_a.to_str().unwrap(), "status"])
        .output()
        .expect("failed to run status on A");

    let final_stdout_a = String::from_utf8_lossy(&final_status_a.stdout);
    assert!(
        final_status_a.status.success()
            && final_stdout_a.contains("Peer: ok")
            && final_stdout_a.contains("Consistency: ok"),
        "Server A final status should show Peer: ok and Consistency: ok\nstdout: {final_stdout_a}"
    );

    let final_status_b = Command::new(bin)
        .args(["--base-path", base_b.to_str().unwrap(), "status"])
        .output()
        .expect("failed to run status on B");

    let final_stdout_b = String::from_utf8_lossy(&final_status_b.stdout);
    assert!(
        final_status_b.status.success()
            && final_stdout_b.contains("Peer: ok")
            && final_stdout_b.contains("Consistency: ok"),
        "Server B final status should show Peer: ok and Consistency: ok\nstdout: {final_stdout_b}"
    );

    // Read final alias files and verify they're identical.
    let final_aliases_a =
        fs::read_to_string(base_a.join("var/lib/alias_sync/auto_aliases")).unwrap();
    let final_aliases_b =
        fs::read_to_string(base_b.join("var/lib/alias_sync/auto_aliases")).unwrap();

    assert_eq!(
        final_aliases_a, final_aliases_b,
        "Final alias files should be identical"
    );

    let final_count = final_aliases_a.lines().filter(|l| l.contains(':')).count();
    println!("  Both servers consistent, {} aliases each", final_count);

    // Verify seed data survived: parse the original seed and confirm every
    // alias from it is still present in the final file.
    let (seed_parsed, _) = alias_file::parse(&seed_content);
    let (final_parsed, _) = alias_file::parse(&final_aliases_a);
    for entry in &seed_parsed.entries {
        match entry {
            alias_file::FileEntry::Conforming(a) => {
                assert!(
                    final_parsed.contains_alias(&a.alias),
                    "Seed alias '{}' should survive in final file",
                    a.alias
                );
            }
            alias_file::FileEntry::LegacyAlias { alias, .. } => {
                assert!(
                    final_parsed.contains_alias(alias),
                    "Seed legacy alias '{alias}' should survive in final file"
                );
            }
            alias_file::FileEntry::Other(_) => {}
        }
    }
    println!(
        "  All {} seed aliases preserved through sync transactions",
        seed_parsed.alias_count()
    );

    // ── Phase 9: Shutdown daemons ─────────────────────────────────────
    println!("\nPhase 9: Shutting down daemons...");
    drop(_guard_b);
    drop(_guard_a);
    println!("  Both daemons stopped cleanly");

    println!("\n  PASSED — Full dual-daemon .deb lifecycle test complete!");
}

/// Full dual-daemon lifecycle test: install two .deb packages via dpkg,
/// start both daemons in degraded mode, exchange certificates, verify
/// connectivity, create aliases at realistic and rapid-fire rates,
/// verify error handling, and confirm final consistency.
#[test]
#[ignore]
fn dual_daemon_deb_lifecycle() {
    println!("\n=== dual_daemon_deb_lifecycle ===");
    println!("  This test installs two .deb packages, starts both daemons,");
    println!("  exchanges certificates, and runs real sync transactions.\n");

    dual_daemon_lifecycle_impl(bin_path(), Path::new("target/debian"));
}

/// Full dual-daemon lifecycle test using arm64 cross-compiled binaries.
/// Requires: qemu-user-static installed, `just deb-arm64` run first.
/// The arm64 binaries run transparently via binfmt_misc.
#[test]
#[ignore]
fn arm64_dual_daemon_deb_lifecycle() {
    println!("\n=== arm64_dual_daemon_deb_lifecycle ===");
    println!("  This test uses arm64 cross-compiled binaries via qemu-user-static.\n");

    let arm64_bin = "target/aarch64-unknown-linux-musl/release/alias_sync";

    // Verify the arm64 binary exists.
    if !Path::new(arm64_bin).exists() {
        panic!(
            "arm64 binary not found at {arm64_bin}.\n\
             Run 'just deb-arm64' first."
        );
    }

    // Verify it actually runs (qemu-user-static + binfmt_misc working).
    let check = Command::new(arm64_bin)
        .arg("--help")
        .output()
        .expect("failed to execute arm64 binary — is qemu-user-static installed?");
    if !check.status.success() {
        panic!(
            "arm64 binary failed to run. Ensure qemu-user-static is installed \
             and binfmt_misc is registered.\nstderr: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    println!("  arm64 binary runs via qemu — binfmt_misc working");

    dual_daemon_lifecycle_impl(arm64_bin, Path::new("target/debian"));
}
