//! Crash recovery: handles stale transactions left by dead processes.

use crate::SyncEngine;
use crate::error::SyncError;
use crate::traits::{SyncLock, SyncStorage, TransactionStore, Transport};
use crate::types::{RecoveryAction, SyncOutcome, SyncRequest, SyncResponse, TransactionState};

impl<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock>
    SyncEngine<S, J, L>
{
    /// Recover all stale transactions.
    ///
    /// Called by the initiator under the lock before starting a new transaction.
    /// Also usable standalone for periodic recovery.
    pub fn recover(&self, transport: &dyn Transport) -> Result<Vec<RecoveryAction>, SyncError> {
        let _guard = self
            .lock
            .try_acquire()
            .map_err(SyncError::Storage)?
            .ok_or(SyncError::LockBusy)?;

        self.recover_stale(transport)
    }

    /// Internal recovery that assumes the lock is already held.
    pub(crate) fn recover_stale(
        &self,
        transport: &dyn Transport,
    ) -> Result<Vec<RecoveryAction>, SyncError> {
        let stale_ids = self
            .txn_store
            .list_stale()
            .map_err(SyncError::TransactionStore)?;

        let mut actions = Vec::new();

        for id in stale_ids {
            let record = self
                .txn_store
                .load(&id)
                .map_err(SyncError::TransactionStore)?;

            let record = match record {
                Some(r) => r,
                None => continue, // Already cleaned up.
            };

            match record.state {
                TransactionState::Staged => {
                    // Never reached the peer. Safe to delete.
                    self.txn_store
                        .delete(&id)
                        .map_err(SyncError::TransactionStore)?;
                    actions.push(RecoveryAction::DeletedStale);
                }
                TransactionState::Sent => {
                    // May have reached the peer. Resend (responder is idempotent).
                    let request = SyncRequest {
                        expected_fingerprint: record.expected_fingerprint.clone(),
                        new_content: record.new_content.clone(),
                    };
                    let response = self.send_request(transport, &request)?;

                    match response {
                        SyncResponse::Committed => {
                            self.storage
                                .write(&record.new_content)
                                .map_err(SyncError::Storage)?;
                            self.txn_store
                                .delete(&id)
                                .map_err(SyncError::TransactionStore)?;
                            actions.push(RecoveryAction::Resent(SyncOutcome::Committed));
                        }
                        SyncResponse::AlreadyDone => {
                            self.storage
                                .write(&record.new_content)
                                .map_err(SyncError::Storage)?;
                            self.txn_store
                                .delete(&id)
                                .map_err(SyncError::TransactionStore)?;
                            actions.push(RecoveryAction::Resent(SyncOutcome::AlreadyDone));
                        }
                        SyncResponse::Busy => {
                            // Peer is busy. Leave transaction for next recovery attempt.
                            return Err(SyncError::PeerBusy);
                        }
                        SyncResponse::Mismatch => {
                            // Data has diverged. Delete transaction, report.
                            self.txn_store
                                .delete(&id)
                                .map_err(SyncError::TransactionStore)?;
                            return Err(SyncError::Mismatch);
                        }
                        SyncResponse::Error(msg) => {
                            return Err(SyncError::PeerError(msg));
                        }
                    }
                }
            }
        }

        Ok(actions)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::SyncEngine;
    use crate::test_support::{MockLock, MockStorage, MockTransactionStore, MockTransport};
    use crate::traits::TransactionStore;
    use crate::types::{
        RecoveryAction, SyncOutcome, SyncResponse, TransactionRecord, TransactionState,
    };

    fn make_engine(initial_data: &[u8]) -> SyncEngine<MockStorage, MockTransactionStore, MockLock> {
        SyncEngine::new(
            MockStorage::new(initial_data),
            MockTransactionStore::new(),
            MockLock::new(),
        )
    }

    fn fingerprint(data: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(data);
        format!("{hash:x}")
    }

    #[test]
    fn no_stale_transactions() {
        let engine = make_engine(b"data");
        let transport = MockTransport::responding_with(SyncResponse::Committed);
        let actions = engine.recover(&transport).unwrap();
        assert!(actions.is_empty());
    }

    #[test]
    fn staged_transaction_deleted() {
        let engine = make_engine(b"data");
        let transport = MockTransport::responding_with(SyncResponse::Committed);

        // Manually create a staged transaction.
        let record = TransactionRecord {
            id: "stale-staged".to_string(),
            state: TransactionState::Staged,
            expected_fingerprint: fingerprint(b"data"),
            new_content: b"new".to_vec(),
        };
        engine.txn_store.persist_staged(&record).unwrap();
        *engine.txn_store.stale_ids.borrow_mut() = vec!["stale-staged".into()];

        let actions = engine.recover(&transport).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions.first().unwrap(), &RecoveryAction::DeletedStale);
        // Transaction should be gone.
        assert!(!engine.txn_store.contains("stale-staged"));
    }

    #[test]
    fn sent_transaction_resend_committed() {
        let engine = make_engine(b"old data");
        let transport = MockTransport::responding_with(SyncResponse::Committed);

        let record = TransactionRecord {
            id: "stale-sent".to_string(),
            state: TransactionState::Sent,
            expected_fingerprint: fingerprint(b"old data"),
            new_content: b"new data".to_vec(),
        };
        engine.txn_store.persist_staged(&record).unwrap();
        engine.txn_store.mark_sent("stale-sent").unwrap();
        *engine.txn_store.stale_ids.borrow_mut() = vec!["stale-sent".into()];

        let actions = engine.recover(&transport).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions.first().unwrap(),
            &RecoveryAction::Resent(SyncOutcome::Committed)
        );
        // Local storage should be updated.
        assert_eq!(engine.storage.current_data(), b"new data");
        // Transaction should be cleaned up.
        assert!(!engine.txn_store.contains("stale-sent"));
    }

    #[test]
    fn sent_transaction_resend_already_done() {
        let engine = make_engine(b"old data");
        let transport = MockTransport::responding_with(SyncResponse::AlreadyDone);

        let record = TransactionRecord {
            id: "stale-sent-2".to_string(),
            state: TransactionState::Sent,
            expected_fingerprint: fingerprint(b"old data"),
            new_content: b"new data".to_vec(),
        };
        engine.txn_store.persist_staged(&record).unwrap();
        engine.txn_store.mark_sent("stale-sent-2").unwrap();
        *engine.txn_store.stale_ids.borrow_mut() = vec!["stale-sent-2".into()];

        let actions = engine.recover(&transport).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions.first().unwrap(),
            &RecoveryAction::Resent(SyncOutcome::AlreadyDone)
        );
        assert_eq!(engine.storage.current_data(), b"new data");
        assert!(!engine.txn_store.contains("stale-sent-2"));
    }

    #[test]
    fn sent_transaction_peer_busy_leaves_for_retry() {
        let engine = make_engine(b"data");
        let transport = MockTransport::responding_with(SyncResponse::Busy);

        let record = TransactionRecord {
            id: "stale-busy".to_string(),
            state: TransactionState::Sent,
            expected_fingerprint: fingerprint(b"data"),
            new_content: b"new".to_vec(),
        };
        engine.txn_store.persist_staged(&record).unwrap();
        engine.txn_store.mark_sent("stale-busy").unwrap();
        *engine.txn_store.stale_ids.borrow_mut() = vec!["stale-busy".into()];

        let result = engine.recover(&transport);
        assert!(result.is_err());
        // Transaction should still exist (left for next retry).
        assert!(engine.txn_store.contains("stale-busy"));
    }
}
