#![allow(clippy::unwrap_used)]

use crate::SyncEngine;
use crate::test_support::{
    LoopbackTransport, MockLock, MockStorage, MockTransactionStore, MockTransport,
};
use crate::traits::TransactionStore;
use crate::types::{
    RecoveryAction, SyncOutcome, SyncResponse, TransactionRecord, TransactionState,
};

fn fingerprint(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(data);
    format!("{hash:x}")
}

#[test]
fn loopback_round_trip() {
    // Two peers start with the same data.
    let initiator_engine = SyncEngine::new(
        MockStorage::new(b"shared data"),
        MockTransactionStore::new(),
        MockLock::new(),
    );
    let responder_engine = SyncEngine::new(
        MockStorage::new(b"shared data"),
        MockTransactionStore::new(),
        MockLock::new(),
    );

    let transport = LoopbackTransport::new(&responder_engine);

    // Initiator modifies data.
    let result = initiator_engine.initiate(&transport, |_current| Ok(b"updated data".to_vec()));
    let outcome = result.unwrap();
    assert_eq!(outcome, SyncOutcome::Committed);

    // Both peers should now have the same updated data.
    assert_eq!(initiator_engine.storage.current_data(), b"updated data");
    assert_eq!(responder_engine.storage.current_data(), b"updated data");

    // No stale transactions.
    assert_eq!(initiator_engine.txn_store.count(), 0);
}

#[test]
fn crash_recovery_round_trip() {
    // Simulate: initiator crashed after sending, before local commit.
    // The responder already committed the data.
    let initiator_engine = SyncEngine::new(
        MockStorage::new(b"old data"),
        MockTransactionStore::new(),
        MockLock::new(),
    );
    let responder_engine = SyncEngine::new(
        // Responder already has the new data (committed before initiator crash).
        MockStorage::new(b"new data"),
        MockTransactionStore::new(),
        MockLock::new(),
    );

    // Plant a stale "sent" transaction in the initiator's store.
    let record = TransactionRecord {
        id: "crashed-tx".to_string(),
        state: TransactionState::Sent,
        expected_fingerprint: fingerprint(b"old data"),
        new_content: b"new data".to_vec(),
    };
    initiator_engine.txn_store.persist_staged(&record).unwrap();
    initiator_engine.txn_store.mark_sent("crashed-tx").unwrap();
    *initiator_engine.txn_store.stale_ids.borrow_mut() = vec!["crashed-tx".into()];

    let transport = LoopbackTransport::new(&responder_engine);

    // Recovery should resend, get AlreadyDone, and commit locally.
    let actions = initiator_engine.recover(&transport).unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(
        actions.first().unwrap(),
        &RecoveryAction::Resent(SyncOutcome::AlreadyDone)
    );

    // Initiator should now have the new data too.
    assert_eq!(initiator_engine.storage.current_data(), b"new data");
    assert_eq!(initiator_engine.txn_store.count(), 0);
}

#[test]
fn initiator_runs_recovery_before_new_transaction() {
    // A stale transaction exists when a new initiate() is called.
    // The initiator should recover it first, then proceed.
    let initiator_engine = SyncEngine::new(
        MockStorage::new(b"base data"),
        MockTransactionStore::new(),
        MockLock::new(),
    );

    // Plant a stale staged transaction (will just be deleted).
    let record = TransactionRecord {
        id: "old-staged".to_string(),
        state: TransactionState::Staged,
        expected_fingerprint: fingerprint(b"ancient"),
        new_content: b"stale content".to_vec(),
    };
    initiator_engine.txn_store.persist_staged(&record).unwrap();
    *initiator_engine.txn_store.stale_ids.borrow_mut() = vec!["old-staged".into()];

    // Use a mock transport that returns Committed for the new transaction.
    let transport = MockTransport::responding_with(SyncResponse::Committed);

    let result = initiator_engine.initiate(&transport, |_current| Ok(b"new content".to_vec()));
    let outcome = result.unwrap();
    assert_eq!(outcome, SyncOutcome::Committed);

    // Storage should have the new content.
    assert_eq!(initiator_engine.storage.current_data(), b"new content");
    // Both the stale and the new transaction should be cleaned up.
    assert_eq!(initiator_engine.txn_store.count(), 0);
}
