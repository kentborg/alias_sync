//! Retry logic: re-sending specific transactions after transport failures.

use crate::SyncEngine;
use crate::error::SyncError;
use crate::traits::{SyncLock, SyncStorage, TransactionStore, Transport};
use crate::types::{SyncOutcome, SyncResponse, TransactionState};

impl<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock>
    SyncEngine<S, J, L>
{
    /// Retry a specific transaction that failed during transport.
    ///
    /// This method is called when `initiate()` returns `SyncError::TransportAfterSend`.
    /// It re-sends the already-prepared transaction without acquiring the lock or
    /// calling prepare again.
    ///
    /// Returns the same outcomes as `initiate()`: `Ok(SyncOutcome)` on success,
    /// or `Err(SyncError)` on failure.
    ///
    /// The transaction file is:
    /// - Deleted on success (Committed/AlreadyDone) or definitive failure (Mismatch)
    /// - Left in place on transport error (for further retry or daemon recovery)
    pub fn retry_transaction(
        &self,
        transport: &dyn Transport,
        txn_id: &str,
    ) -> Result<SyncOutcome, SyncError> {
        // Acquire lock to prevent concurrent operations.
        let _guard = self
            .lock
            .try_acquire()
            .map_err(SyncError::Storage)?
            .ok_or(SyncError::LockBusy)?;

        // Load the transaction record.
        let record = self
            .txn_store
            .load(txn_id)
            .map_err(SyncError::TransactionStore)?
            .ok_or_else(|| {
                SyncError::TransactionStore(format!("transaction {txn_id} not found").into())
            })?;

        // Verify it's in Sent state (should always be true for TransportAfterSend).
        if record.state != TransactionState::Sent {
            return Err(SyncError::TransactionStore(
                format!(
                    "transaction {txn_id} is in {:?} state, expected Sent",
                    record.state
                )
                .into(),
            ));
        }

        // Re-send the request.
        let request = crate::types::SyncRequest {
            expected_fingerprint: record.expected_fingerprint.clone(),
            new_content: record.new_content.clone(),
        };
        let response = self.send_request(transport, &request)?;

        // Handle response (same logic as initiator.rs and recovery.rs Sent case).
        match response {
            SyncResponse::Committed => {
                self.storage
                    .write(&record.new_content)
                    .map_err(SyncError::Storage)?;
                self.txn_store
                    .delete(txn_id)
                    .map_err(SyncError::TransactionStore)?;
                Ok(SyncOutcome::Committed)
            }
            SyncResponse::AlreadyDone => {
                self.storage
                    .write(&record.new_content)
                    .map_err(SyncError::Storage)?;
                self.txn_store
                    .delete(txn_id)
                    .map_err(SyncError::TransactionStore)?;
                Ok(SyncOutcome::AlreadyDone)
            }
            SyncResponse::Busy => {
                // Peer is busy. Leave transaction for next retry.
                Err(SyncError::PeerBusy)
            }
            SyncResponse::Mismatch => {
                // Data has diverged. Delete transaction, report.
                self.txn_store
                    .delete(txn_id)
                    .map_err(SyncError::TransactionStore)?;
                Err(SyncError::Mismatch)
            }
            SyncResponse::Error(msg) => {
                // Peer error. Delete transaction (not retryable).
                self.txn_store
                    .delete(txn_id)
                    .map_err(SyncError::TransactionStore)?;
                Err(SyncError::PeerError(msg))
            }
        }
    }

    /// Abandon a transaction after retries are exhausted.
    ///
    /// Deletes the transaction file to prevent the daemon recovery thread from
    /// completing it later (which would contradict the error reported to the user).
    ///
    /// This should only be called by the process that owns the transaction (same PID).
    /// No lock is needed because `list_stale()` will not find transactions owned
    /// by a living process.
    pub fn abandon_transaction(&self, txn_id: &str) -> Result<(), SyncError> {
        self.txn_store
            .delete(txn_id)
            .map_err(SyncError::TransactionStore)
    }
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
