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
            Err(SyncError::Transport(source)) => {
                // Transport error after marked sent: return the txn_id so caller can retry.
                Err(SyncError::TransportAfterSend { txn_id, source })
            }
            Err(e) => {
                // Other codec/unexpected errors: leave file for crash recovery.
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
#[path = "initiator_tests.rs"]
mod tests;
