#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn display_messages() {
    assert_eq!(SyncError::LockBusy.to_string(), "lock is busy");
    assert_eq!(SyncError::PeerBusy.to_string(), "peer is busy");
    assert_eq!(
        SyncError::Mismatch.to_string(),
        "fingerprint mismatch: data has diverged"
    );
    let transport_err = SyncError::Transport("connection refused".into());
    assert!(transport_err.to_string().contains("connection refused"));

    let transport_after_send = SyncError::TransportAfterSend {
        txn_id: "test-txn-123".to_string(),
        source: "connection reset".into(),
    };
    let msg = transport_after_send.to_string();
    assert!(msg.contains("test-txn-123"));
    assert!(msg.contains("connection reset"));
}

#[test]
fn is_std_error() {
    let e = SyncError::LockBusy;
    let _: &dyn std::error::Error = &e;
}

#[test]
fn box_error_construction() {
    // Verify BoxError can be created from various error types.
    let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
    let boxed: BoxError = Box::new(io_err);
    assert!(boxed.to_string().contains("gone"));

    // And used in SyncError variants.
    let sync_err = SyncError::Storage(boxed);
    assert!(sync_err.to_string().contains("gone"));
}
