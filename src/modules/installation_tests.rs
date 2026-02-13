#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

/// Modify the process-wide PATH environment variable.
///
/// # Why unsafe
/// `std::env::set_var` is unsafe in Rust 2024 because environment variables
/// are process-global. Mutating them while another thread calls `getenv` is
/// undefined behavior.
///
/// # Why this is OK here
/// This test (`test_run_setup`) is the *only* test in this module that touches
/// PATH, and it is a single `#[test]` function (not split into parallel tests)
/// specifically to avoid races. It saves PATH at the start and restores it
/// at the end.
unsafe fn set_path(value: &str) {
    unsafe { std::env::set_var("PATH", value) };
}

#[test]
fn test_generate_cert_produces_valid_pem() {
    let (key_pem, cert_pem) = generate_self_signed_cert("test-cn").unwrap();

    assert!(key_pem.contains("BEGIN PRIVATE KEY"));
    assert!(key_pem.contains("END PRIVATE KEY"));
    assert!(cert_pem.contains("BEGIN CERTIFICATE"));
    assert!(cert_pem.contains("END CERTIFICATE"));
}

#[test]
fn test_generate_cert_different_each_time() {
    let (key1, _) = generate_self_signed_cert("test1").unwrap();
    let (key2, _) = generate_self_signed_cert("test2").unwrap();
    assert_ne!(key1, key2);
}

#[test]
fn test_run_cmd_success() {
    let result = run_cmd("/bin/true", &[]);
    assert!(result.is_ok());
}

#[test]
fn test_run_cmd_failure() {
    let result = run_cmd("/bin/false", &[]);
    assert!(result.is_err());
}

#[test]
fn test_run_cmd_allow_failure_success() {
    assert!(run_cmd_allow_failure("/bin/true", &[]));
}

#[test]
fn test_run_cmd_allow_failure_failure() {
    assert!(!run_cmd_allow_failure("/bin/false", &[]));
}

#[test]
fn test_run_cmd_stdout_captures_output() {
    let output = run_cmd_stdout("/bin/echo", &["hello"]).unwrap();
    assert_eq!(output.trim(), "hello");
}

/// Create a mock postalias script in a tempdir.
fn create_mock_postalias(base: &Path) {
    let mock_bin = base.join("usr/sbin");
    fs::create_dir_all(&mock_bin).unwrap();
    fs::write(mock_bin.join("postalias"), "#!/bin/sh\ntouch \"$1.db\"\n").unwrap();
    Command::new("/bin/chmod")
        .args(["+x", &mock_bin.join("postalias").to_string_lossy()])
        .status()
        .unwrap();
}

/// Test run_setup: creates directories, config, certs, alias file;
/// writes correct config values; and is idempotent.
///
/// Combined into one test because each run_setup call requires PATH
/// manipulation (to find the mock postalias), and PATH is process-global.
/// Running these as separate parallel tests causes races.
#[test]
fn test_run_setup() {
    let old_path = std::env::var("PATH").unwrap_or_default();

    // --- Part 1: creates directories and files ---
    let temp1 = tempfile::TempDir::new().unwrap();
    let base1 = temp1.path();
    create_mock_postalias(base1);
    // SAFETY: see set_path doc comment.
    unsafe { set_path(&format!("{}:{old_path}", base1.join("usr/sbin").display())) };

    run_setup(base1, Some(8001), Some("localhost:8002".to_string())).unwrap();

    assert!(base1.join("etc/alias_sync").is_dir());
    assert!(base1.join("var/lib/alias_sync").is_dir());
    assert!(base1.join("etc/alias_sync/config.toml").exists());
    assert!(base1.join("etc/alias_sync/server.key").exists());
    assert!(base1.join("etc/alias_sync/server.crt").exists());
    assert!(base1.join("var/lib/alias_sync/auto_aliases").exists());

    // --- Part 2: writes correct config values ---
    let temp2 = tempfile::TempDir::new().unwrap();
    let base2 = temp2.path();
    create_mock_postalias(base2);
    // SAFETY: see set_path doc comment.
    unsafe { set_path(&format!("{}:{old_path}", base2.join("usr/sbin").display())) };

    run_setup(base2, Some(9001), Some("peer.example.com:9002".to_string())).unwrap();

    let config = fs::read_to_string(base2.join("etc/alias_sync/config.toml")).unwrap();
    assert!(config.contains("listen_port = 9001"));
    assert!(config.contains("peer_address = \"peer.example.com:9002\""));

    // --- Part 3: idempotent (second run doesn't overwrite) ---
    // Re-use base1 which already has config/certs from part 1.
    // SAFETY: see set_path doc comment.
    unsafe { set_path(&format!("{}:{old_path}", base1.join("usr/sbin").display())) };

    let config_before = fs::read_to_string(base1.join("etc/alias_sync/config.toml")).unwrap();
    let key_before = fs::read_to_string(base1.join("etc/alias_sync/server.key")).unwrap();

    run_setup(base1, Some(9999), Some("other:9999".to_string())).unwrap();

    let config_after = fs::read_to_string(base1.join("etc/alias_sync/config.toml")).unwrap();
    let key_after = fs::read_to_string(base1.join("etc/alias_sync/server.key")).unwrap();

    // Restore PATH before assertions.
    // SAFETY: see set_path doc comment.
    unsafe { set_path(&old_path) };

    assert_eq!(
        config_before, config_after,
        "config should not be overwritten"
    );
    assert_eq!(key_before, key_after, "key should not be overwritten");
}
