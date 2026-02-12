//! Responder logic: handles incoming sync requests from the peer.

use crate::SyncEngine;
use crate::codec;
use crate::error::SyncError;
use crate::traits::{SyncLock, SyncStorage, TransactionStore};
use crate::types::{SyncRequest, SyncResponse};

impl<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock>
    SyncEngine<S, J, L>
{
    /// Handle an incoming sync request.
    ///
    /// Acquires the lock, checks fingerprints, and applies the change
    /// if appropriate. Returns a `SyncResponse` for the peer.
    pub fn handle_request(&self, request: &SyncRequest<S::Data, S::Fingerprint>) -> SyncResponse {
        // Try to acquire the lock.
        let _guard = match self.lock.try_acquire() {
            Ok(Some(guard)) => guard,
            Ok(None) => return SyncResponse::Busy,
            Err(_) => return SyncResponse::Error("lock error".into()),
        };

        // Read current data.
        let current_data = match self.storage.read() {
            Ok(data) => data,
            Err(e) => return SyncResponse::Error(format!("storage read: {e}")),
        };

        // Compute fingerprints.
        let current_fp = match self.storage.fingerprint(&current_data) {
            Ok(fp) => fp,
            Err(e) => return SyncResponse::Error(format!("fingerprint: {e}")),
        };
        let new_fp = match self.storage.fingerprint(&request.new_content) {
            Ok(fp) => fp,
            Err(e) => return SyncResponse::Error(format!("fingerprint: {e}")),
        };

        // CRITICAL ORDER: check AlreadyDone BEFORE Mismatch.
        // During crash recovery the initiator resends with a stale
        // expected_fingerprint, but new_content already matches.
        if current_fp == new_fp {
            return SyncResponse::AlreadyDone;
        }

        if current_fp == request.expected_fingerprint {
            // Fingerprint matches expectation -- apply the change.
            if let Err(e) = self.storage.write(&request.new_content) {
                return SyncResponse::Error(format!("storage write: {e}"));
            }
            return SyncResponse::Committed;
        }

        SyncResponse::Mismatch
    }

    /// Handle raw bytes from the transport layer.
    ///
    /// Decodes the request, calls `handle_request`, encodes the response.
    /// Returns encoded response bytes, or a `SyncError` on codec failure.
    pub fn handle_raw_request(&self, raw: &[u8]) -> Result<Vec<u8>, SyncError> {
        let request = codec::decode_request(raw)?;
        let response = self.handle_request(&request);
        codec::encode_response(&response)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "responder_tests.rs"]
mod tests;
