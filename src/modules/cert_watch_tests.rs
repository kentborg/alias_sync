#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use std::fs;
use tempfile::TempDir;

/// Generate a self-signed EC P-256 test certificate.
fn generate_test_cert(cn: &str) -> (String, String) {
    let key_pair = rcgen::KeyPair::generate().expect("keygen failed");
    let mut params =
        rcgen::CertificateParams::new(vec!["localhost".to_string()]).expect("cert params failed");
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, cn);
    let cert = params.self_signed(&key_pair).expect("self-sign failed");
    (key_pair.serialize_pem(), cert.pem())
}

/// Create a test config directory with certificate files.
fn setup_cert_dir(
    dir: &Path,
    server_cn: &str,
    include_peer: bool,
) -> (String, String, Option<String>) {
    let config_dir = dir.join("etc/alias_sync");
    fs::create_dir_all(&config_dir).unwrap();

    let (server_key, server_cert) = generate_test_cert(server_cn);
    fs::write(config_dir.join(SERVER_KEY), &server_key).unwrap();
    fs::write(config_dir.join(SERVER_CERT), &server_cert).unwrap();

    let peer_cert = if include_peer {
        let (_, cert) = generate_test_cert("peer-server");
        fs::write(config_dir.join(PEER_CERT), &cert).unwrap();
        Some(cert)
    } else {
        None
    };

    (server_key, server_cert, peer_cert)
}

/// Create an initial TlsState for testing.
fn make_tls_state(
    server_key: &str,
    server_cert: &str,
    peer_cert: Option<&str>,
) -> Arc<RwLock<TlsState>> {
    let material = CertMaterial::from_pem(
        server_key.as_bytes(),
        server_cert.as_bytes(),
        peer_cert.map(|c| c.as_bytes()),
    )
    .unwrap();
    let state = TlsState::from_material(&material).unwrap();
    Arc::new(RwLock::new(state))
}

#[test]
fn no_change_returns_unchanged() {
    let temp = TempDir::new().unwrap();
    let (key, cert, peer) = setup_cert_dir(temp.path(), "server-a", true);
    let tls_state = make_tls_state(&key, &cert, peer.as_deref());

    let mut watcher = CertWatcher::new(temp.path(), tls_state);

    // First check triggers a reload (last_mtimes are all None initially).
    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadedHealthy),
        "first check should reload: {result:?}"
    );

    // Second check with no changes should be Unchanged.
    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::Unchanged),
        "second check should be unchanged: {result:?}"
    );
}

#[test]
fn cert_change_triggers_reload() {
    let temp = TempDir::new().unwrap();
    let (key, cert, _peer) = setup_cert_dir(temp.path(), "server-a", true);
    let tls_state = make_tls_state(&key, &cert, Some(&_peer.unwrap()));

    let mut watcher = CertWatcher::new(temp.path(), Arc::clone(&tls_state));

    // Prime the mtime cache.
    let _ = watcher.check_once();
    assert!(matches!(watcher.check_once(), CertCheckResult::Unchanged));

    // Replace server cert with a new one. Sleep briefly to ensure
    // the filesystem records a different mtime (some filesystems
    // have coarse timestamp granularity).
    std::thread::sleep(Duration::from_millis(50));
    let (new_key, new_cert) = generate_test_cert("server-a-rotated");
    let config_dir = temp.path().join("etc/alias_sync");
    fs::write(config_dir.join(SERVER_KEY), &new_key).unwrap();
    fs::write(config_dir.join(SERVER_CERT), &new_cert).unwrap();

    // Need a matching peer cert for the new key to build full config.
    // (The existing peer cert is still there from setup.)
    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadedHealthy),
        "should reload after cert change: {result:?}"
    );
}

#[test]
fn missing_peer_cert_is_degraded() {
    let temp = TempDir::new().unwrap();
    let (key, cert, _) = setup_cert_dir(temp.path(), "server-a", false);
    let tls_state = make_tls_state(&key, &cert, None);

    let mut watcher = CertWatcher::new(temp.path(), tls_state);

    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadedDegraded),
        "missing peer cert should be degraded: {result:?}"
    );
}

#[test]
fn corrupt_key_preserves_previous_state() {
    let temp = TempDir::new().unwrap();
    let (key, cert, peer) = setup_cert_dir(temp.path(), "server-a", true);
    let tls_state = make_tls_state(&key, &cert, peer.as_deref());

    let mut watcher = CertWatcher::new(temp.path(), Arc::clone(&tls_state));

    // Prime with valid certs.
    let _ = watcher.check_once();

    // Corrupt the server key. Sleep briefly to ensure mtime differs.
    std::thread::sleep(Duration::from_millis(50));
    let config_dir = temp.path().join("etc/alias_sync");
    fs::write(config_dir.join(SERVER_KEY), "not a valid key").unwrap();

    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadFailed(_)),
        "corrupt key should fail: {result:?}"
    );

    // Previous TLS state should be preserved (not degraded).
    let guard = tls_state.read().unwrap();
    assert!(
        !guard.is_degraded(),
        "previous healthy state should be preserved after failed reload"
    );
}

#[test]
fn removing_peer_cert_transitions_to_degraded() {
    let temp = TempDir::new().unwrap();
    let (key, cert, peer) = setup_cert_dir(temp.path(), "server-a", true);
    let tls_state = make_tls_state(&key, &cert, peer.as_deref());

    let mut watcher = CertWatcher::new(temp.path(), Arc::clone(&tls_state));

    // Prime with healthy state.
    let result = watcher.check_once();
    assert!(matches!(result, CertCheckResult::ReloadedHealthy));

    // Remove peer cert. Sleep briefly to ensure mtime differs.
    std::thread::sleep(Duration::from_millis(50));
    let config_dir = temp.path().join("etc/alias_sync");
    fs::remove_file(config_dir.join(PEER_CERT)).unwrap();

    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadedDegraded),
        "removing peer cert should go to degraded: {result:?}"
    );

    // TLS state should now be degraded.
    let guard = tls_state.read().unwrap();
    assert!(guard.is_degraded());
}

#[test]
fn adding_peer_cert_transitions_to_healthy() {
    let temp = TempDir::new().unwrap();
    let (key, cert, _) = setup_cert_dir(temp.path(), "server-a", false);
    let tls_state = make_tls_state(&key, &cert, None);

    let mut watcher = CertWatcher::new(temp.path(), Arc::clone(&tls_state));

    // Prime in degraded state.
    let result = watcher.check_once();
    assert!(matches!(result, CertCheckResult::ReloadedDegraded));
    assert!(tls_state.read().unwrap().is_degraded());

    // Add peer cert. Sleep briefly to ensure mtime differs.
    std::thread::sleep(Duration::from_millis(50));
    let (_, peer_cert) = generate_test_cert("peer-server");
    let config_dir = temp.path().join("etc/alias_sync");
    fs::write(config_dir.join(PEER_CERT), &peer_cert).unwrap();

    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadedHealthy),
        "adding peer cert should go to healthy: {result:?}"
    );
    assert!(!tls_state.read().unwrap().is_degraded());
}

#[test]
fn poll_interval_adapts_to_state() {
    let temp = TempDir::new().unwrap();
    let (key, cert, peer) = setup_cert_dir(temp.path(), "server-a", true);
    let tls_state = make_tls_state(&key, &cert, peer.as_deref());

    let mut watcher = CertWatcher::new(temp.path(), tls_state);

    // After healthy reload, interval should be 30s.
    let _ = watcher.check_once();
    assert_eq!(watcher.poll_interval, CERT_POLL_INTERVAL_HEALTHY);

    // After removing peer cert (degraded), interval should be 5s.
    std::thread::sleep(Duration::from_millis(50));
    let config_dir = temp.path().join("etc/alias_sync");
    fs::remove_file(config_dir.join(PEER_CERT)).unwrap();
    let _ = watcher.check_once();
    assert_eq!(watcher.poll_interval, CERT_POLL_INTERVAL_DEGRADED);
}

#[test]
fn missing_key_file_fails_reload() {
    let temp = TempDir::new().unwrap();
    let config_dir = temp.path().join("etc/alias_sync");
    fs::create_dir_all(&config_dir).unwrap();

    // Only write cert, not key.
    let (_, cert) = generate_test_cert("server-a");
    fs::write(config_dir.join(SERVER_CERT), &cert).unwrap();

    let (key, _, _) = setup_cert_dir(temp.path(), "dummy", false);
    let tls_state = make_tls_state(&key, &cert, None);

    // Remove the key file that setup_cert_dir created.
    fs::remove_file(config_dir.join(SERVER_KEY)).unwrap();

    let mut watcher = CertWatcher::new(temp.path(), tls_state);
    let result = watcher.check_once();
    assert!(
        matches!(result, CertCheckResult::ReloadFailed(_)),
        "missing key should fail: {result:?}"
    );
}

#[test]
fn file_mtime_returns_none_for_missing() {
    assert!(file_mtime(Path::new("/nonexistent/file")).is_none());
}

#[test]
fn file_mtime_returns_some_for_existing() {
    let temp = TempDir::new().unwrap();
    let path = temp.path().join("test.txt");
    fs::write(&path, "test").unwrap();
    assert!(file_mtime(&path).is_some());
}

#[test]
fn shutdown_flag_stops_run() {
    let temp = TempDir::new().unwrap();
    let (key, cert, _) = setup_cert_dir(temp.path(), "server-a", false);
    let tls_state = make_tls_state(&key, &cert, None);

    let mut watcher = CertWatcher::new(temp.path(), tls_state);

    // Set shutdown before running; should return immediately.
    let shutdown = Arc::new(AtomicBool::new(true));
    watcher.run(&shutdown);
    // If we get here, the run loop respected the shutdown flag.
}
