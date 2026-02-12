//! Wire types and internal state for the sync protocol.

use serde::{Deserialize, Serialize};

/// Request sent from initiator to responder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncRequest<D, F> {
    /// Fingerprint of the data the initiator believes both peers currently have.
    pub expected_fingerprint: F,
    /// The complete new data to apply.
    pub new_content: D,
}

/// Response from responder to initiator.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum SyncResponse {
    /// Change applied successfully.
    Committed,
    /// Responder already has this content (idempotent success).
    AlreadyDone,
    /// Responder is currently handling another transaction.
    Busy,
    /// Responder's current data does not match expected_fingerprint.
    Mismatch,
    /// Something else went wrong.
    Error(String),
}

/// Successful outcome returned by `SyncEngine::initiate()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// The change was committed on both peers.
    Committed,
    /// Both peers already had this content.
    AlreadyDone,
}

/// State of a persisted transaction record.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TransactionState {
    /// Persisted locally, not yet sent to peer.
    Staged,
    /// Sent (or about to be sent) to peer.
    Sent,
}

/// A persisted transaction for crash recovery.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TransactionRecord<D, F> {
    /// Unique identifier for this transaction.
    pub id: String,
    /// Current state of the transaction.
    pub state: TransactionState,
    /// Fingerprint of the data before the change.
    pub expected_fingerprint: F,
    /// The new data to apply.
    pub new_content: D,
}

/// Action to take during crash recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Transaction was staged but never sent; deleted safely.
    DeletedStale,
    /// Transaction was resent and committed.
    Resent(SyncOutcome),
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "types_tests.rs"]
mod tests;
