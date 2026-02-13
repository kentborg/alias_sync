#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use crate::test_support::{MockLock, MockStorage, MockTransactionStore, MockTransport};
use crate::types::{SyncResponse, TransactionRecord, TransactionState};

#[test]
fn retry_transaction_committed() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    // Persist a transaction in Sent state.
    let txn_id = "txn-123";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    // Set up transport to return Committed.
    let transport = MockTransport::responding_with(SyncResponse::Committed);

    // Retry the transaction.
    let outcome = engine.retry_transaction(&transport, txn_id).unwrap();
    assert_eq!(outcome, SyncOutcome::Committed);

    // Verify storage was updated.
    let current = engine.storage.current_data();
    assert_eq!(current, b"updated");

    // Verify transaction file was deleted.
    assert!(engine.txn_store.load(txn_id).unwrap().is_none());
}

#[test]
fn retry_transaction_already_done() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-456";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::AlreadyDone);

    let outcome = engine.retry_transaction(&transport, txn_id).unwrap();
    assert_eq!(outcome, SyncOutcome::AlreadyDone);

    // Verify storage was updated and transaction deleted.
    let current = engine.storage.current_data();
    assert_eq!(current, b"updated");
    assert!(engine.txn_store.load(txn_id).unwrap().is_none());
}

#[test]
fn retry_transaction_busy() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-789";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Busy);

    let err = engine.retry_transaction(&transport, txn_id).unwrap_err();
    assert!(matches!(err, SyncError::PeerBusy));

    // Transaction file should remain (for future retry).
    assert!(engine.txn_store.load(txn_id).unwrap().is_some());
}

#[test]
fn retry_transaction_mismatch() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-mismatch";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Mismatch);

    let err = engine.retry_transaction(&transport, txn_id).unwrap_err();
    assert!(matches!(err, SyncError::Mismatch));

    // Transaction file should be deleted (definitive failure).
    assert!(engine.txn_store.load(txn_id).unwrap().is_none());
}

#[test]
fn retry_transaction_peer_error() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-error";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Error("peer panic".to_string()));

    let err = engine.retry_transaction(&transport, txn_id).unwrap_err();
    assert!(matches!(err, SyncError::PeerError(_)));

    // Transaction file should be deleted (not retryable).
    assert!(engine.txn_store.load(txn_id).unwrap().is_none());
}

#[test]
fn retry_transaction_transport_error() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-transport";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Committed);
    *transport.fail.borrow_mut() = true;

    let err = engine.retry_transaction(&transport, txn_id).unwrap_err();
    assert!(matches!(err, SyncError::Transport(_)));

    // Transaction file should remain (for future retry).
    assert!(engine.txn_store.load(txn_id).unwrap().is_some());
}

#[test]
fn retry_transaction_not_found() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();
    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Committed);

    let err = engine
        .retry_transaction(&transport, "nonexistent")
        .unwrap_err();
    assert!(matches!(err, SyncError::TransactionStore(_)));
    assert!(err.to_string().contains("not found"));
}

#[test]
fn retry_transaction_wrong_state() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-staged";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Staged,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    // Don't mark as sent.

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Committed);

    let err = engine.retry_transaction(&transport, txn_id).unwrap_err();
    assert!(matches!(err, SyncError::TransactionStore(_)));
    assert!(err.to_string().contains("Staged"));
    assert!(err.to_string().contains("expected Sent"));
}

#[test]
fn abandon_transaction_deletes_file() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();

    let txn_id = "txn-abandon";
    let record = TransactionRecord {
        id: txn_id.to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: "fp-initial".to_string(),
        new_content: b"updated".to_vec(),
    };
    txn_store.persist_staged(&record).unwrap();
    txn_store.mark_sent(txn_id).unwrap();

    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    // Verify file exists.
    assert!(engine.txn_store.load(txn_id).unwrap().is_some());

    // Abandon the transaction.
    engine.abandon_transaction(txn_id).unwrap();

    // Verify file is gone.
    assert!(engine.txn_store.load(txn_id).unwrap().is_none());
}

#[test]
fn abandon_transaction_nonexistent() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();
    let lock = MockLock::new();
    let engine = SyncEngine::new(storage, txn_store, lock);

    // Abandoning a nonexistent transaction should succeed (idempotent).
    // The mock delete() returns Ok even if the file doesn't exist.
    engine.abandon_transaction("nonexistent").unwrap();
}

#[test]
fn retry_transaction_lock_busy() {
    let storage = MockStorage::new(b"initial");
    let txn_store = MockTransactionStore::new();
    let lock = MockLock::already_held();
    let engine = SyncEngine::new(storage, txn_store, lock);

    let transport = MockTransport::responding_with(SyncResponse::Committed);

    let err = engine.retry_transaction(&transport, "any-id").unwrap_err();
    assert!(matches!(err, SyncError::LockBusy));
}
