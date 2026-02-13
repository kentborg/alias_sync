#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use sync_protocol::TransactionState;

// ── Wire format tests ───────────────────────────────────────

#[test]
fn wire_message_sync_request_round_trip() {
    let msg = WireMessage::SyncRequest {
        transaction_id: "tx-123".to_string(),
        timestamp: "2026-01-15T12:00:00Z".to_string(),
        expected_fingerprint: "abc123".to_string(),
        new_content: "file content".to_string(),
    };
    let json = serde_json::to_string(&msg).unwrap();
    let decoded: WireMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(msg, decoded);
    assert!(json.contains("\"type\":\"sync_request\""));
    assert!(json.contains("\"transaction_id\":\"tx-123\""));
    assert!(json.contains("\"timestamp\":\"2026-01-15T12:00:00Z\""));
}

#[test]
fn wire_message_sync_response_round_trip() {
    let msg = WireMessage::SyncResponse {
        transaction_id: "tx-456".to_string(),
        result: SyncResult::Committed,
    };
    let json = serde_json::to_string(&msg).unwrap();
    let decoded: WireMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(msg, decoded);
    assert!(json.contains("\"type\":\"sync_response\""));
    assert!(json.contains("\"transaction_id\":\"tx-456\""));
}

#[test]
fn wire_message_status_request_round_trip() {
    let msg = WireMessage::StatusRequest;
    let json = serde_json::to_string(&msg).unwrap();
    let decoded: WireMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(msg, decoded);
    assert!(json.contains("\"type\":\"status_request\""));
}

#[test]
fn wire_message_status_response_round_trip() {
    let msg = WireMessage::StatusResponse {
        fingerprint: "deadbeef".to_string(),
        alias_count: 42,
    };
    let json = serde_json::to_string(&msg).unwrap();
    let decoded: WireMessage = serde_json::from_str(&json).unwrap();
    assert_eq!(msg, decoded);
    assert!(json.contains("\"type\":\"status_response\""));
}

#[test]
fn sync_result_all_variants() {
    let variants = vec![
        SyncResult::Committed,
        SyncResult::AlreadyDone,
        SyncResult::Busy,
        SyncResult::Mismatch,
        SyncResult::Error {
            message: "oops".to_string(),
        },
    ];
    for variant in variants {
        let msg = WireMessage::SyncResponse {
            transaction_id: "tx-test".to_string(),
            result: variant.clone(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let decoded: WireMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, decoded);
    }
}

#[test]
fn conversion_sync_request_round_trip() {
    let sync_req = SyncRequest {
        expected_fingerprint: "fp123".to_string(),
        new_content: "content".to_string(),
    };
    let wire = sync_request_to_wire(&sync_req);
    match wire {
        WireMessage::SyncRequest {
            transaction_id,
            timestamp,
            expected_fingerprint,
            new_content,
        } => {
            assert!(!transaction_id.is_empty());
            assert!(!timestamp.is_empty());
            let back = wire_to_sync_request(expected_fingerprint, new_content);
            assert_eq!(sync_req, back);
        }
        _ => panic!("expected SyncRequest"),
    }
}

#[test]
fn conversion_sync_response_round_trip() {
    let responses = vec![
        SyncResponse::Committed,
        SyncResponse::AlreadyDone,
        SyncResponse::Busy,
        SyncResponse::Mismatch,
        SyncResponse::Error("err".into()),
    ];
    for resp in responses {
        let result = sync_response_to_result(&resp);
        let back = result_to_sync_response(&result);
        assert_eq!(resp, back);
    }
}

// ── AliasStorage tests ──────────────────────────────────────

#[test]
fn alias_storage_read_write_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let alias_path = dir.path().join("test_aliases");

    // Create a minimal alias file.
    let content = "# Auto-generated aliases\ntest: user@example.com\n";
    fs::write(&alias_path, content).unwrap();

    let storage = AliasStorage::new_without_postalias(alias_path.clone());

    // Read normalizes content.
    let data = storage.read().unwrap();
    assert!(!data.is_empty());

    // Fingerprint is deterministic.
    let fp1 = storage.fingerprint(&data).unwrap();
    let fp2 = storage.fingerprint(&data).unwrap();
    assert_eq!(fp1, fp2);
    assert!(!fp1.is_empty());

    // Different data produces different fingerprint.
    let fp3 = storage.fingerprint(&"different".to_string()).unwrap();
    assert_ne!(fp1, fp3);
}

// ── FileTransactionStore tests ──────────────────────────────

#[test]
fn file_transaction_store_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileTransactionStore::new(dir.path().to_path_buf());

    let record = TransactionRecord {
        id: "tx-001".to_string(),
        state: TransactionState::Staged,
        expected_fingerprint: "fp-abc".to_string(),
        new_content: "file content".to_string(),
    };

    // Persist staged.
    store.persist_staged(&record).unwrap();
    let loaded = store.load("tx-001").unwrap().unwrap();
    assert_eq!(loaded.id, "tx-001");
    assert_eq!(loaded.state, TransactionState::Staged);

    // Mark sent.
    store.mark_sent("tx-001").unwrap();
    let loaded = store.load("tx-001").unwrap().unwrap();
    assert_eq!(loaded.id, "tx-001");
    // The file was renamed, content preserved.

    // Delete.
    store.delete("tx-001").unwrap();
    assert!(store.load("tx-001").unwrap().is_none());
}

#[test]
fn file_transaction_store_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileTransactionStore::new(dir.path().to_path_buf());
    assert!(store.load("nonexistent").unwrap().is_none());
    // Delete of nonexistent is a no-op.
    store.delete("nonexistent").unwrap();
}

#[test]
fn file_transaction_store_list_stale_dead_pid() {
    let dir = tempfile::tempdir().unwrap();
    // Create a sent file with a PID that's definitely dead (PID 1 is init,
    // but we'll use a very high PID that almost certainly doesn't exist).
    let fake_pid = 999_999;
    let filename = format!("sent.{fake_pid}_stale-tx-id");
    fs::write(dir.path().join(filename), "{}").unwrap();

    let store = FileTransactionStore::new(dir.path().to_path_buf());
    let stale = store.list_stale().unwrap();
    // The fake PID should be dead, so "stale-tx-id" should appear.
    assert!(stale.contains(&"stale-tx-id".to_string()));
}

#[test]
fn file_transaction_store_list_stale_alive_pid() {
    let dir = tempfile::tempdir().unwrap();
    // Use our own PID — definitely alive.
    let our_pid = std::process::id();
    let filename = format!("sent.{our_pid}_alive-tx-id");
    fs::write(dir.path().join(filename), "{}").unwrap();

    let store = FileTransactionStore::new(dir.path().to_path_buf());
    let stale = store.list_stale().unwrap();
    // Our PID is alive, so this should NOT be stale.
    assert!(!stale.contains(&"alive-tx-id".to_string()));
}

// ── FileSyncLock tests ──────────────────────────────────────

#[test]
fn file_sync_lock_acquire_release() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("sync.lock");
    let lock = FileSyncLock::new(lock_path.clone());

    // Acquire.
    let guard = lock.try_acquire().unwrap();
    assert!(guard.is_some());

    // Drop guard to release.
    drop(guard);

    // Should be able to acquire again.
    let guard2 = lock.try_acquire().unwrap();
    assert!(guard2.is_some());
}

#[test]
fn file_sync_lock_second_acquire_returns_none() {
    let dir = tempfile::tempdir().unwrap();
    let lock_path = dir.path().join("sync.lock");
    let lock = FileSyncLock::new(lock_path);

    let _guard = lock.try_acquire().unwrap().unwrap();

    // Second acquire should return None (lock held).
    let result = lock.try_acquire().unwrap();
    assert!(result.is_none());
}

// ── Prepare callback tests ──────────────────────────────────

#[test]
fn prepare_add_creates_new_alias() {
    let initial = "# Auto-generated aliases\n";
    let result = prepare_add(initial, "newalias", "user@example.com", "Test alias").unwrap();
    assert!(result.contains("newalias"));
    assert!(result.contains("user@example.com"));
    assert!(result.contains("Test alias"));
}

#[test]
fn prepare_add_rejects_duplicate() {
    let initial = "# alias_sync auto-generated aliases — 2026-01-15 Test \u{2014} \nnewalias: user@example.com\n";
    let result = prepare_add(initial, "newalias", "other@example.com", "Another");
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(err.to_string().contains("already exists"));
}

// ── Inbound message handler tests ───────────────────────────

#[test]
fn handle_inbound_status_request() {
    let dir = tempfile::tempdir().unwrap();
    let alias_path = dir.path().join("test_aliases");
    fs::write(&alias_path, "# Auto-generated aliases\n").unwrap();

    let resp_bytes = handle_inbound_message(
        b"{\"type\":\"status_request\"}",
        &build_test_engine(dir.path()),
        &alias_path,
    );
    let resp: WireMessage = serde_json::from_slice(&resp_bytes).unwrap();
    match resp {
        WireMessage::StatusResponse {
            fingerprint,
            alias_count,
        } => {
            assert!(!fingerprint.is_empty());
            assert_eq!(alias_count, 0);
        }
        other => panic!("expected StatusResponse, got: {:?}", other),
    }
}

#[test]
fn handle_inbound_invalid_json() {
    let dir = tempfile::tempdir().unwrap();
    let alias_path = dir.path().join("test_aliases");
    fs::write(&alias_path, "").unwrap();

    let resp_bytes =
        handle_inbound_message(b"not json", &build_test_engine(dir.path()), &alias_path);
    let resp: WireMessage = serde_json::from_slice(&resp_bytes).unwrap();
    match resp {
        WireMessage::SyncResponse {
            transaction_id,
            result: SyncResult::Error { message },
        } => {
            assert_eq!(transaction_id, "unknown");
            assert!(message.contains("deserialization error"));
        }
        other => panic!("expected Error response, got: {:?}", other),
    }
}

/// Build a test engine (skips postalias).
fn build_test_engine(dir: &Path) -> AppEngine {
    let alias_path = dir.join("test_aliases");
    let lock_path = dir.join("sync.lock");
    SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path),
        FileTransactionStore::new(dir.to_path_buf()),
        FileSyncLock::new(lock_path),
    )
}

// ── Build status response tests ─────────────────────────────

#[test]
fn build_status_response_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let alias_path = dir.path().join("aliases");
    fs::write(&alias_path, "# header\n").unwrap();

    let resp = build_status_response(&alias_path);
    match resp {
        WireMessage::StatusResponse {
            fingerprint,
            alias_count,
        } => {
            assert!(!fingerprint.is_empty());
            assert_eq!(alias_count, 0);
        }
        other => panic!("expected StatusResponse, got: {:?}", other),
    }
}

#[test]
fn build_status_response_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let alias_path = dir.path().join("nonexistent");

    let resp = build_status_response(&alias_path);
    match resp {
        WireMessage::SyncResponse {
            transaction_id,
            result: SyncResult::Error { message },
        } => {
            assert_eq!(transaction_id, "unknown");
            assert!(message.contains("failed to read alias file"));
        }
        other => panic!("expected Error, got: {:?}", other),
    }
}

// ── Helper: generate test certs ─────────────────────────────

/// Generate a self-signed EC P-256 cert/key pair for testing.
fn generate_test_cert(cn: &str) -> (String, String) {
    let key_pair = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, cn);
    let cert = params.self_signed(&key_pair).unwrap();
    (cert.pem(), key_pair.serialize_pem())
}

/// Set up a pair of TLS states: a and b know each other.
fn make_tls_pair() -> (Arc<RwLock<TlsState>>, Arc<RwLock<TlsState>>) {
    let (cert_a, key_a) = generate_test_cert("server-a");
    let (cert_b, key_b) = generate_test_cert("server-b");

    let material_a =
        CertMaterial::from_pem(key_a.as_bytes(), cert_a.as_bytes(), Some(cert_b.as_bytes()))
            .unwrap();
    let material_b =
        CertMaterial::from_pem(key_b.as_bytes(), cert_b.as_bytes(), Some(cert_a.as_bytes()))
            .unwrap();

    let state_a = TlsState::from_material(&material_a).unwrap();
    let state_b = TlsState::from_material(&material_b).unwrap();

    (
        Arc::new(RwLock::new(state_a)),
        Arc::new(RwLock::new(state_b)),
    )
}

// ── Two-instance integration test ───────────────────────────

/// Capstone test: two daemon instances on localhost with real mTLS.
///
/// 1. Set up two temp directories with alias files
/// 2. Generate test certs, exchange peer certs
/// 3. Start listener for instance B
/// 4. Instance A initiates sync (add alias)
/// 5. Verify alias appears on both sides with matching fingerprints
#[test]
fn two_instance_sync() {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();

    // Create initial alias files (same content = matching fingerprints).
    let initial_content = "# alias_sync auto-generated aliases\n";
    let alias_path_a = dir_a.path().join("auto_aliases");
    let alias_path_b = dir_b.path().join("auto_aliases");
    fs::write(&alias_path_a, initial_content).unwrap();
    fs::write(&alias_path_b, initial_content).unwrap();

    // Lock file paths.
    let lock_path_a = dir_a.path().join("sync.lock");
    let lock_path_b = dir_b.path().join("sync.lock");

    // Set up TLS.
    let (tls_a, tls_b) = make_tls_pair();

    // Build engine B and start its listener on a random port.
    let engine_b = Arc::new(SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path_b.clone()),
        FileTransactionStore::new(dir_b.path().to_path_buf()),
        FileSyncLock::new(lock_path_b),
    ));

    let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
    let port_b = listener_b.local_addr().unwrap().port();

    let shutdown_b = Arc::new(AtomicBool::new(false));
    let shutdown_b_clone = Arc::clone(&shutdown_b);
    let engine_b_clone = Arc::clone(&engine_b);
    let alias_path_b_clone = alias_path_b.clone();

    let listener_handle = thread::spawn(move || {
        let handler = move |request_bytes: &[u8]| -> Vec<u8> {
            handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
        };
        let _ = listener_b.run(&handler, &shutdown_b_clone);
    });

    // Give listener time to start.
    thread::sleep(Duration::from_millis(50));

    // Build engine A and initiate sync.
    let engine_a = SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path_a.clone()),
        FileTransactionStore::new(dir_a.path().to_path_buf()),
        FileSyncLock::new(lock_path_a),
    );

    let peer_transport_a = PeerTransport::new(
        format!("127.0.0.1:{port_b}"),
        Arc::clone(&tls_a),
        Timeouts {
            connect: Duration::from_secs(2),
            handshake: Duration::from_secs(2),
            request: Duration::from_secs(5),
        },
    );
    let app_transport_a = AppTransport::new(&peer_transport_a);

    let outcome = engine_a
        .initiate(&app_transport_a, |current| {
            prepare_add(
                current,
                "testalias",
                "user@example.com",
                "Integration test alias",
            )
        })
        .unwrap();

    assert_eq!(outcome, SyncOutcome::Committed);

    // Read both alias files.
    let content_a = fs::read_to_string(&alias_path_a).unwrap();
    let content_b = fs::read_to_string(&alias_path_b).unwrap();

    // Both should contain the new alias.
    assert!(
        content_a.contains("testalias"),
        "alias not found on instance A"
    );
    assert!(
        content_b.contains("testalias"),
        "alias not found on instance B"
    );

    // Fingerprints should match.
    let fp_a = alias_file::fingerprint(content_a.as_bytes());
    let fp_b = alias_file::fingerprint(content_b.as_bytes());
    assert_eq!(fp_a, fp_b, "fingerprints diverged after sync");

    // Shutdown listener.
    shutdown_b.store(true, Ordering::Relaxed);
    listener_handle.join().unwrap();
}

/// Test: status request/response over the wire between two instances.
#[test]
fn two_instance_status() {
    let dir_b = tempfile::tempdir().unwrap();

    // Create alias file with some content.
    let alias_path_b = dir_b.path().join("auto_aliases");
    fs::write(&alias_path_b, "# alias_sync auto-generated aliases\n").unwrap();

    let (tls_a, tls_b) = make_tls_pair();

    // Start listener B.
    let engine_b = Arc::new(SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path_b.clone()),
        FileTransactionStore::new(dir_b.path().to_path_buf()),
        FileSyncLock::new(dir_b.path().join("sync.lock")),
    ));

    let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
    let port_b = listener_b.local_addr().unwrap().port();

    let shutdown_b = Arc::new(AtomicBool::new(false));
    let shutdown_b_clone = Arc::clone(&shutdown_b);
    let engine_b_clone = Arc::clone(&engine_b);
    let alias_path_b_clone = alias_path_b.clone();

    let listener_handle = thread::spawn(move || {
        let handler = move |request_bytes: &[u8]| -> Vec<u8> {
            handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
        };
        let _ = listener_b.run(&handler, &shutdown_b_clone);
    });

    thread::sleep(Duration::from_millis(50));

    // Send status request from A.
    let peer_transport_a = PeerTransport::new(
        format!("127.0.0.1:{port_b}"),
        tls_a,
        Timeouts {
            connect: Duration::from_secs(2),
            handshake: Duration::from_secs(2),
            request: Duration::from_secs(5),
        },
    );

    let status_msg = WireMessage::StatusRequest;
    let wire_bytes = serde_json::to_vec(&status_msg).unwrap();
    let response_bytes = peer_transport_a.exchange(&wire_bytes).unwrap();
    let response: WireMessage = serde_json::from_slice(&response_bytes).unwrap();

    match response {
        WireMessage::StatusResponse {
            fingerprint,
            alias_count,
        } => {
            assert!(!fingerprint.is_empty());
            assert_eq!(alias_count, 0);
        }
        other => panic!("expected StatusResponse, got: {:?}", other),
    }

    // Shutdown.
    shutdown_b.store(true, Ordering::Relaxed);
    listener_handle.join().unwrap();
}

/// Test: sync detects conflict (alias already exists on responder side).
#[test]
fn two_instance_mismatch_detection() {
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();

    // Instance B has a different alias file content (simulates divergence).
    let alias_path_a = dir_a.path().join("auto_aliases");
    let alias_path_b = dir_b.path().join("auto_aliases");
    fs::write(&alias_path_a, "# header A\n").unwrap();
    fs::write(
        &alias_path_b,
        "# header B - different content\nextra: line@here.com\n",
    )
    .unwrap();

    let (tls_a, tls_b) = make_tls_pair();

    // Start B.
    let engine_b = Arc::new(SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path_b.clone()),
        FileTransactionStore::new(dir_b.path().to_path_buf()),
        FileSyncLock::new(dir_b.path().join("sync.lock")),
    ));

    let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
    let port_b = listener_b.local_addr().unwrap().port();

    let shutdown_b = Arc::new(AtomicBool::new(false));
    let shutdown_b_clone = Arc::clone(&shutdown_b);
    let engine_b_clone = Arc::clone(&engine_b);
    let alias_path_b_clone = alias_path_b.clone();

    let listener_handle = thread::spawn(move || {
        let handler = move |request_bytes: &[u8]| -> Vec<u8> {
            handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
        };
        let _ = listener_b.run(&handler, &shutdown_b_clone);
    });

    thread::sleep(Duration::from_millis(50));

    // Engine A tries to sync — fingerprints won't match.
    let engine_a = SyncEngine::new(
        AliasStorage::new_without_postalias(alias_path_a.clone()),
        FileTransactionStore::new(dir_a.path().to_path_buf()),
        FileSyncLock::new(dir_a.path().join("sync.lock")),
    );

    let peer_transport_a = PeerTransport::new(
        format!("127.0.0.1:{port_b}"),
        tls_a,
        Timeouts {
            connect: Duration::from_secs(2),
            handshake: Duration::from_secs(2),
            request: Duration::from_secs(5),
        },
    );
    let app_transport_a = AppTransport::new(&peer_transport_a);

    let result = engine_a.initiate(&app_transport_a, |current| {
        prepare_add(current, "newalias", "user@example.com", "Test")
    });

    // Should get Mismatch because A and B have different content.
    match result {
        Err(SyncError::Mismatch) => {} // Expected.
        other => panic!("expected Mismatch, got: {:?}", other),
    }

    // Shutdown.
    shutdown_b.store(true, Ordering::Relaxed);
    listener_handle.join().unwrap();
}
