//! Initiator logic: drives outbound sync operations.

use crate::SyncEngine;
use crate::codec;
use crate::error::{BoxError, SyncError};
use crate::traits::{SyncLock, SyncStorage, TransactionStore, Transport};
use crate::types::{SyncOutcome, SyncRequest, SyncResponse, TransactionRecord, TransactionState};

impl<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock>
    SyncEngine<S, J, L>
{
    /// Initiate a sync operation with the peer.
    ///
    /// `prepare` is called under the lock with the current data.
    /// It returns the new content to sync. This is where application-specific
    /// logic (e.g., adding an alias) happens.
    ///
    /// Steps (from spec):
    /// 1. Acquire lock
    /// 2. Run crash recovery on stale transactions
    /// 3. Read current data
    /// 4. Call prepare callback
    /// 5. Compute expected_fingerprint
    /// 6. Persist transaction as Staged
    /// 7. Mark transaction as Sent
    /// 8. Send request via transport
    /// 9. On Committed/AlreadyDone: write locally, delete transaction
    /// 10. On error: clean up, return error
    /// 11. Release lock (guard drop)
    pub fn initiate(
        &self,
        transport: &dyn Transport,
        prepare: impl FnOnce(&S::Data) -> Result<S::Data, BoxError>,
    ) -> Result<SyncOutcome, SyncError> {
        // Step 1: Acquire lock.
        let _guard = self
            .lock
            .try_acquire()
            .map_err(SyncError::Storage)?
            .ok_or(SyncError::LockBusy)?;

        // Step 2: Run crash recovery on stale transactions.
        self.recover_stale(transport)?;

        // Step 3: Read current data.
        let current_data = self.storage.read().map_err(SyncError::Storage)?;

        // Step 4: Call prepare callback.
        let new_content = prepare(&current_data).map_err(SyncError::PrepareFailed)?;

        // Step 5: Compute expected_fingerprint.
        let expected_fingerprint = self
            .storage
            .fingerprint(&current_data)
            .map_err(SyncError::Storage)?;

        // Generate transaction ID.
        let txn_id = uuid::Uuid::new_v4().to_string();

        // Step 6: Persist transaction as Staged.
        let record = TransactionRecord {
            id: txn_id.clone(),
            state: TransactionState::Staged,
            expected_fingerprint: expected_fingerprint.clone(),
            new_content: new_content.clone(),
        };
        if let Err(e) = self.txn_store.persist_staged(&record) {
            // Before transaction file exists: just release lock.
            return Err(SyncError::TransactionStore(e));
        }

        // Step 7: Mark transaction as Sent (BEFORE network activity).
        if let Err(e) = self.txn_store.mark_sent(&txn_id) {
            // Staged not yet sent: delete transaction file.
            let _ = self.txn_store.delete(&txn_id);
            return Err(SyncError::TransactionStore(e));
        }

        // Step 8: Send request via transport.
        let request = SyncRequest {
            expected_fingerprint,
            new_content: new_content.clone(),
        };
        let response = self.send_request(transport, &request);

        // Steps 9-12: Handle response.
        match response {
            Ok(SyncResponse::Committed) => {
                // Write locally, delete transaction.
                if let Err(e) = self.storage.write(&new_content) {
                    // Local commit failure after peer committed.
                    // Delete transaction, report for manual resolution.
                    let _ = self.txn_store.delete(&txn_id);
                    return Err(SyncError::Storage(e));
                }
                let _ = self.txn_store.delete(&txn_id);
                Ok(SyncOutcome::Committed)
            }
            Ok(SyncResponse::AlreadyDone) => {
                // Write locally (ensure consistency), delete transaction.
                if let Err(e) = self.storage.write(&new_content) {
                    let _ = self.txn_store.delete(&txn_id);
                    return Err(SyncError::Storage(e));
                }
                let _ = self.txn_store.delete(&txn_id);
                Ok(SyncOutcome::AlreadyDone)
            }
            Ok(SyncResponse::Busy) => {
                let _ = self.txn_store.delete(&txn_id);
                Err(SyncError::PeerBusy)
            }
            Ok(SyncResponse::Mismatch) => {
                let _ = self.txn_store.delete(&txn_id);
                Err(SyncError::Mismatch)
            }
            Ok(SyncResponse::Error(msg)) => {
                let _ = self.txn_store.delete(&txn_id);
                Err(SyncError::PeerError(msg))
            }
            Err(e) => {
                // Transport error after marked sent: LEAVE file for crash recovery.
                Err(e)
            }
        }
    }

    /// Send a sync request and decode the response.
    ///
    /// Used by both initiator and recovery paths.
    pub(crate) fn send_request(
        &self,
        transport: &dyn Transport,
        request: &SyncRequest<S::Data, S::Fingerprint>,
    ) -> Result<SyncResponse, SyncError> {
        let request_bytes = codec::encode_request(request)?;
        let response_bytes = transport
            .exchange(&request_bytes)
            .map_err(SyncError::Transport)?;
        codec::decode_response(&response_bytes)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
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
            Err(SyncError::Transport(_)) => {}
            other => panic!("expected Transport error, got: {other:?}"),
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
        let transport =
            MockTransport::responding_with(SyncResponse::Error("internal error".into()));
        let result = engine.initiate(&transport, |_| Ok(b"new".to_vec()));
        match result {
            Err(SyncError::PeerError(msg)) => {
                assert!(msg.contains("internal error"));
            }
            other => panic!("expected PeerError, got: {other:?}"),
        }
        assert_eq!(engine.txn_store.count(), 0);
    }
}
