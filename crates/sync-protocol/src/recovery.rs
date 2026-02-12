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
#[path = "recovery_tests.rs"]
mod tests;
