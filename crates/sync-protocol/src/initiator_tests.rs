#![allow(clippy::unwrap_used)]

use crate::SyncEngine;
use crate::error::SyncError;
use crate::test_support::{MockLock, MockStorage, MockTransactionStore, MockTransport};
use crate::types::{SyncOutcome, SyncResponse};

fn make_engine(initial_data: &[u8]) -> SyncEngine<MockStorage, MockTransactionStore, MockLock> {
    SyncEngine::new(
        MockStorage::new(initial_data),
        MockTransactionStore::new(),
        MockLock::new(),
    )
}

#[test]
fn committed_success() {
    let engine = make_engine(b"old data");
    let transport = MockTransport::responding_with(SyncResponse::Committed);
    let result = engine.initiate(&transport, |_current| Ok(b"new data".to_vec()));
    let outcome = result.unwrap();
    assert_eq!(outcome, SyncOutcome::Committed);
    // Verify local storage was updated.
    assert_eq!(engine.storage.current_data(), b"new data");
    // Verify transaction was cleaned up.
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn already_done_success() {
    let engine = make_engine(b"old data");
    let transport = MockTransport::responding_with(SyncResponse::AlreadyDone);
    let result = engine.initiate(&transport, |_current| Ok(b"new data".to_vec()));
    let outcome = result.unwrap();
    assert_eq!(outcome, SyncOutcome::AlreadyDone);
    // Local storage should still be updated for consistency.
    assert_eq!(engine.storage.current_data(), b"new data");
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn lock_busy_error() {
    let engine = SyncEngine::new(
        MockStorage::new(b"data"),
        MockTransactionStore::new(),
        MockLock::already_held(),
    );
    let transport = MockTransport::responding_with(SyncResponse::Committed);
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::LockBusy) => {}
        other => panic!("expected LockBusy, got: {other:?}"),
    }
}

#[test]
fn prepare_failure() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Committed);
    let result = engine.initiate(&transport, |_| Err("prepare broke".into()));
    match result {
        Err(SyncError::PrepareFailed(e)) => {
            assert!(e.to_string().contains("prepare broke"));
        }
        other => panic!("expected PrepareFailed, got: {other:?}"),
    }
    // No transaction should have been persisted.
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn peer_busy_cleanup() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Busy);
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::PeerBusy) => {}
        other => panic!("expected PeerBusy, got: {other:?}"),
    }
    // Transaction should be cleaned up.
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn mismatch_cleanup() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Mismatch);
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::Mismatch) => {}
        other => panic!("expected Mismatch, got: {other:?}"),
    }
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn transport_error_leaves_transaction_for_recovery() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Committed);
    *transport.fail.borrow_mut() = true;
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::TransportAfterSend { txn_id, .. }) => {
            // Verify we got a transaction ID back.
            assert!(!txn_id.is_empty());
        }
        other => panic!("expected TransportAfterSend error, got: {other:?}"),
    }
    // Transaction should be LEFT for crash recovery (marked sent).
    assert_eq!(engine.txn_store.count(), 1);
}

#[test]
fn local_commit_failure_after_peer_committed() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Committed);
    // Make storage.write() fail after the peer has committed.
    *engine.storage.fail_write.borrow_mut() = true;
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::Storage(e)) => {
            assert!(e.to_string().contains("mock write failure"));
        }
        other => panic!("expected Storage error, got: {other:?}"),
    }
    // Transaction should be cleaned up (peers diverged, needs manual resolution).
    assert_eq!(engine.txn_store.count(), 0);
}

#[test]
fn peer_error_response() {
    let engine = make_engine(b"data");
    let transport = MockTransport::responding_with(SyncResponse::Error("internal error".into()));
    let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
    match result {
        Err(SyncError::PeerError(msg)) => {
            assert!(msg.contains("internal error"));
        }
        other => panic!("expected PeerError, got: {other:?}"),
    }
    assert_eq!(engine.txn_store.count(), 0);
}
