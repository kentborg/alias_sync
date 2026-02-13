//! Error types for the sync protocol.

use thiserror::Error;

/// Convenience alias for trait method return types.
pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// Errors returned by sync protocol operations.
#[derive(Debug, Error)]
pub enum SyncError {
    /// The local lock is already held by another process.
    #[error("lock is busy")]
    LockBusy,

    /// The peer responded Busy (its lock is held).
    #[error("peer is busy")]
    PeerBusy,

    /// The peer's current data does not match the expected fingerprint.
    #[error("fingerprint mismatch: data has diverged")]
    Mismatch,

    /// The prepare callback failed.
    #[error("prepare failed: {0}")]
    PrepareFailed(BoxError),

    /// Transport error (peer unreachable, connection failed, etc.).
    #[error("transport error: {0}")]
    Transport(BoxError),

    /// Transport error after the transaction was marked Sent.
    ///
    /// The transaction ID is returned so the caller can retry with
    /// `retry_transaction()` instead of starting a new transaction.
    #[error("transport error after send (txn {txn_id}): {source}")]
    TransportAfterSend { txn_id: String, source: BoxError },

    /// Storage read/write error.
    #[error("storage error: {0}")]
    Storage(BoxError),

    /// Transaction store error.
    #[error("transaction store error: {0}")]
    TransactionStore(BoxError),

    /// Failed to encode or decode a wire message.
    #[error("codec error: {0}")]
    Codec(String),

    /// The peer returned an error response.
    #[error("peer error: {0}")]
    PeerError(String),
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
