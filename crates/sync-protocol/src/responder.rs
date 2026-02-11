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
mod tests {
    use crate::SyncEngine;
    use crate::test_support::{MockLock, MockStorage, MockTransactionStore};
    use crate::types::{SyncRequest, SyncResponse};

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
    fn committed_on_matching_fingerprint() {
        let engine = make_engine(b"old data");
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"old data"),
            new_content: b"new data".to_vec(),
        };
        let resp = engine.handle_request(&req);
        assert_eq!(resp, SyncResponse::Committed);
        // Verify storage was updated.
        assert_eq!(engine.storage.current_data(), b"new data");
    }

    #[test]
    fn already_done_when_content_matches() {
        let engine = make_engine(b"current");
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"something old"),
            new_content: b"current".to_vec(),
        };
        let resp = engine.handle_request(&req);
        assert_eq!(resp, SyncResponse::AlreadyDone);
    }

    #[test]
    fn mismatch_when_fingerprints_differ() {
        let engine = make_engine(b"actual data");
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"wrong data"),
            new_content: b"new data".to_vec(),
        };
        let resp = engine.handle_request(&req);
        assert_eq!(resp, SyncResponse::Mismatch);
    }

    #[test]
    fn busy_when_lock_held() {
        let engine = SyncEngine::new(
            MockStorage::new(b"data"),
            MockTransactionStore::new(),
            MockLock::already_held(),
        );
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"data"),
            new_content: b"new".to_vec(),
        };
        let resp = engine.handle_request(&req);
        assert_eq!(resp, SyncResponse::Busy);
    }

    #[test]
    fn error_on_storage_read_failure() {
        let engine = make_engine(b"data");
        *engine.storage.fail_read.borrow_mut() = true;
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"data"),
            new_content: b"new".to_vec(),
        };
        let resp = engine.handle_request(&req);
        match resp {
            SyncResponse::Error(msg) => assert!(msg.contains("storage read")),
            other => panic!("expected Error, got: {other:?}"),
        }
    }

    #[test]
    fn error_on_storage_write_failure() {
        let engine = make_engine(b"data");
        *engine.storage.fail_write.borrow_mut() = true;
        let req = SyncRequest {
            expected_fingerprint: fingerprint(b"data"),
            new_content: b"new data".to_vec(),
        };
        let resp = engine.handle_request(&req);
        match resp {
            SyncResponse::Error(msg) => assert!(msg.contains("storage write")),
            other => panic!("expected Error, got: {other:?}"),
        }
    }

    #[test]
    fn already_done_checked_before_mismatch() {
        // This is the critical ordering test from the spec.
        // During crash recovery, initiator resends with stale expected_fp
        // but new_content already matches current. Must return AlreadyDone,
        // not Mismatch.
        let engine = make_engine(b"current");
        let req = SyncRequest {
            // Stale fingerprint -- does NOT match current data.
            expected_fingerprint: fingerprint(b"old stale data"),
            // But new_content IS the current data.
            new_content: b"current".to_vec(),
        };
        let resp = engine.handle_request(&req);
        assert_eq!(resp, SyncResponse::AlreadyDone);
    }
}
