//! Integration tests for the alias_sync binary.
//!
//! These tests run the compiled binary as a child process and verify
//! end-to-end behavior that cannot be tested as unit tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Path to the debug binary, set by Cargo during `cargo test`.
fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_alias_sync")
}

// ── Debug-build safety guard ────────────────────────────────────────

/// The `#[cfg(debug_assertions)]` safety guard in main.rs exits with an
/// error when `--base-path` defaults to "/" (production path) in a debug
/// build.  This prevents accidental operation against real system paths.
#[test]
fn debug_build_rejects_default_base_path() {
    // "status" is an arbitrary subcommand; the guard fires before dispatch.
    let output = Command::new(bin_path())
        .arg("status")
        .output()
        .expect("failed to run binary");

    assert!(
        !output.status.success(),
        "debug build with default base_path should fail"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Debug build requires explicit --base-path"),
        "expected safety guard message, got: {stderr}"
    );
}

// ── Daemon lifecycle ────────────────────────────────────────────────

/// Start the daemon, verify PID file creation, send SIGTERM, and verify
/// clean shutdown with PID file removal.
#[test]
fn daemon_lifecycle_pid_and_clean_shutdown() {
    let tmp = tempfile::tempdir().expect("failed to create temp dir");
    let base = tmp.path();

    // Create required directory structure.
    let config_dir = base.join("etc/alias_sync");
    let var_lib_dir = base.join("var/lib/alias_sync");
    let var_run_dir = base.join("var/run");
    fs::create_dir_all(&config_dir).unwrap();
    fs::create_dir_all(&var_lib_dir).unwrap();
    fs::create_dir_all(&var_run_dir).unwrap();

    // Write minimal config (port 0 lets the OS pick a free port).
    fs::write(
        config_dir.join("config.toml"),
        "listen_port = 0\npeer_address = \"localhost:19999\"\n",
    )
    .unwrap();

    // Generate self-signed cert for TLS initialization.
    let key_pair = rcgen::KeyPair::generate().unwrap();
    let mut params =
        rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "test-daemon");
    let cert = params.self_signed(&key_pair).unwrap();
    fs::write(config_dir.join("server.key"), key_pair.serialize_pem()).unwrap();
    fs::write(config_dir.join("server.crt"), cert.pem()).unwrap();

    // Create empty alias file so AliasStorage reads don't fail.
    fs::write(var_lib_dir.join("auto_aliases"), "").unwrap();

    // Start the daemon with stderr piped for diagnostics.
    let mut child = Command::new(bin_path())
        .arg("--base-path")
        .arg(base)
        .arg("daemon")
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start daemon");

    let pid_file = base.join("var/run/alias_sync.pid");

    // Wait for PID file to appear (up to 5 seconds).
    let start = Instant::now();
    while !pid_file.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
    }

    // If PID file didn't appear, collect diagnostics and fail.
    if !pid_file.exists() {
        let output = child.wait_with_output().expect("failed to collect output");
        let stderr = String::from_utf8_lossy(&output.stderr);
        panic!(
            "PID file was not created within 5 seconds.\n\
             Exit status: {:?}\nStderr: {stderr}",
            output.status
        );
    }

    // Verify PID file content matches the child's PID.
    let pid_str = fs::read_to_string(&pid_file).unwrap();
    let file_pid: u32 = pid_str
        .trim()
        .parse()
        .expect("PID file should contain a number");
    assert_eq!(
        file_pid,
        child.id(),
        "PID file should contain the daemon's PID"
    );

    // Send SIGTERM for graceful shutdown.
    // SAFETY: child.id() is a valid PID of a process we own.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }

    // The daemon sleeps in 1-second increments before checking the
    // shutdown flag, so it should notice within ~1 second.  Allow 10
    // seconds total for thread joining.
    let status = wait_with_timeout(&mut child, Duration::from_secs(10));
    assert!(
        status.success(),
        "daemon should exit 0 after SIGTERM, got: {status}"
    );

    // PID file should be cleaned up.
    assert!(
        !pid_file.exists(),
        "PID file should be removed after clean shutdown"
    );
}

/// Wait for a child process with a timeout.  Kills and panics on timeout.
fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::process::ExitStatus {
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
