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
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn display_messages() {
        assert_eq!(SyncError::LockBusy.to_string(), "lock is busy");
        assert_eq!(SyncError::PeerBusy.to_string(), "peer is busy");
        assert_eq!(
            SyncError::Mismatch.to_string(),
            "fingerprint mismatch: data has diverged"
        );
        let transport_err = SyncError::Transport("connection refused".into());
        assert!(transport_err.to_string().contains("connection refused"));
    }

    #[test]
    fn is_std_error() {
        let e = SyncError::LockBusy;
        let _: &dyn std::error::Error = &e;
    }

    #[test]
    fn box_error_construction() {
        // Verify BoxError can be created from various error types.
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");
        let boxed: BoxError = Box::new(io_err);
        assert!(boxed.to_string().contains("gone"));

        // And used in SyncError variants.
        let sync_err = SyncError::Storage(boxed);
        assert!(sync_err.to_string().contains("gone"));
    }
}
