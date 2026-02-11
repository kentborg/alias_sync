//! Transport and storage traits, sync protocol state machine.
//!
//! Defines the transaction model, crash recovery, initiator flow, and
//! responder logic. Generic -- makes no mention of aliases, e-mail,
//! or files.

pub mod codec;
pub mod error;
mod initiator;
mod recovery;
mod responder;
pub mod traits;
pub mod types;

pub use error::{BoxError, SyncError};
pub use traits::{SyncLock, SyncStorage, TransactionStore, Transport};
pub use types::{
    RecoveryAction, SyncOutcome, SyncRequest, SyncResponse, TransactionRecord, TransactionState,
};

/// The sync engine orchestrates initiator, responder, and recovery logic.
///
/// Generic over storage, transaction store, and lock implementations.
/// Transport is passed by reference to individual operations rather than
/// owned, because the responder path (inbound) does not use transport.
pub struct SyncEngine<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock> {
    pub(crate) storage: S,
    pub(crate) txn_store: J,
    pub(crate) lock: L,
}

impl<S: SyncStorage, J: TransactionStore<S::Data, S::Fingerprint>, L: SyncLock>
    SyncEngine<S, J, L>
{
    /// Create a new sync engine with the given dependencies.
    pub fn new(storage: S, txn_store: J, lock: L) -> Self {
        Self {
            storage,
            txn_store,
            lock,
        }
    }
}

/// In-memory mock implementations for testing.
///
/// These are public so downstream crates can also use them in their tests.
#[cfg(test)]
pub(crate) mod test_support {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use crate::SyncEngine;
    use crate::codec;
    use crate::error::BoxError;
    use crate::traits::{SyncLock, SyncStorage, TransactionStore, Transport};
    use crate::types::{SyncResponse, TransactionRecord, TransactionState};

    /// Mock storage backed by an in-memory byte buffer.
    pub struct MockStorage {
        data: RefCell<Vec<u8>>,
        /// If set, read() will return this error.
        pub fail_read: RefCell<bool>,
        /// If set, write() will return this error.
        pub fail_write: RefCell<bool>,
    }

    impl MockStorage {
        pub fn new(initial: &[u8]) -> Self {
            Self {
                data: RefCell::new(initial.to_vec()),
                fail_read: RefCell::new(false),
                fail_write: RefCell::new(false),
            }
        }

        /// Get a copy of the current data.
        pub fn current_data(&self) -> Vec<u8> {
            self.data.borrow().clone()
        }
    }

    impl SyncStorage for MockStorage {
        type Data = Vec<u8>;
        type Fingerprint = String;

        fn read(&self) -> Result<Vec<u8>, BoxError> {
            if *self.fail_read.borrow() {
                return Err("mock read failure".into());
            }
            Ok(self.data.borrow().clone())
        }

        fn fingerprint(&self, data: &Vec<u8>) -> Result<String, BoxError> {
            use sha2::{Digest, Sha256};
            let hash = Sha256::digest(data);
            Ok(format!("{hash:x}"))
        }

        fn write(&self, data: &Vec<u8>) -> Result<(), BoxError> {
            if *self.fail_write.borrow() {
                return Err("mock write failure".into());
            }
            *self.data.borrow_mut() = data.clone();
            Ok(())
        }
    }

    /// Mock transport that returns a pre-configured response.
    ///
    /// For loopback testing, use `LoopbackTransport` instead.
    pub struct MockTransport {
        response: RefCell<Option<SyncResponse>>,
        /// If set, exchange() will return this error instead.
        pub fail: RefCell<bool>,
    }

    impl MockTransport {
        /// Create a mock that always returns the given response.
        pub fn responding_with(response: SyncResponse) -> Self {
            Self {
                response: RefCell::new(Some(response)),
                fail: RefCell::new(false),
            }
        }
    }

    impl Transport for MockTransport {
        fn exchange(&self, _request_bytes: &[u8]) -> Result<Vec<u8>, BoxError> {
            if *self.fail.borrow() {
                return Err("mock transport failure".into());
            }
            let response = self
                .response
                .borrow()
                .clone()
                .ok_or("no mock response configured")?;
            let bytes = codec::encode_response(&response)?;
            Ok(bytes)
        }
    }

    /// Mock transaction store backed by an in-memory HashMap.
    pub struct MockTransactionStore {
        records: RefCell<HashMap<String, TransactionRecord<Vec<u8>, String>>>,
        /// IDs returned by `list_stale()`.
        pub stale_ids: RefCell<Vec<String>>,
        /// If set, persist_staged() will fail.
        pub fail_persist: RefCell<bool>,
    }

    impl MockTransactionStore {
        pub fn new() -> Self {
            Self {
                records: RefCell::new(HashMap::new()),
                stale_ids: RefCell::new(Vec::new()),
                fail_persist: RefCell::new(false),
            }
        }

        /// Check whether a transaction with the given ID exists.
        pub fn contains(&self, id: &str) -> bool {
            self.records.borrow().contains_key(id)
        }

        /// Get the number of stored transactions.
        pub fn count(&self) -> usize {
            self.records.borrow().len()
        }
    }

    impl Default for MockTransactionStore {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TransactionStore<Vec<u8>, String> for MockTransactionStore {
        fn persist_staged(
            &self,
            record: &TransactionRecord<Vec<u8>, String>,
        ) -> Result<(), BoxError> {
            if *self.fail_persist.borrow() {
                return Err("mock persist failure".into());
            }
            self.records
                .borrow_mut()
                .insert(record.id.clone(), record.clone());
            Ok(())
        }

        fn mark_sent(&self, id: &str) -> Result<(), BoxError> {
            let mut records = self.records.borrow_mut();
            let record = records
                .get_mut(id)
                .ok_or_else(|| format!("transaction {id} not found"))?;
            record.state = TransactionState::Sent;
            Ok(())
        }

        fn load(&self, id: &str) -> Result<Option<TransactionRecord<Vec<u8>, String>>, BoxError> {
            Ok(self.records.borrow().get(id).cloned())
        }

        fn delete(&self, id: &str) -> Result<(), BoxError> {
            self.records.borrow_mut().remove(id);
            Ok(())
        }

        fn list_stale(&self) -> Result<Vec<String>, BoxError> {
            Ok(self.stale_ids.borrow().clone())
        }
    }

    /// Mock lock using a shared Rc<RefCell<bool>> flag.
    pub struct MockLock {
        held: Rc<RefCell<bool>>,
    }

    /// Guard that releases the mock lock on drop.
    pub struct MockLockGuard {
        held: Rc<RefCell<bool>>,
    }

    impl Drop for MockLockGuard {
        fn drop(&mut self) {
            *self.held.borrow_mut() = false;
        }
    }

    impl MockLock {
        pub fn new() -> Self {
            Self {
                held: Rc::new(RefCell::new(false)),
            }
        }

        /// Create a lock that is already held (try_acquire returns None).
        pub fn already_held() -> Self {
            Self {
                held: Rc::new(RefCell::new(true)),
            }
        }
    }

    impl Default for MockLock {
        fn default() -> Self {
            Self::new()
        }
    }

    impl SyncLock for MockLock {
        type Guard = MockLockGuard;

        fn try_acquire(&self) -> Result<Option<Self::Guard>, BoxError> {
            let mut held = self.held.borrow_mut();
            if *held {
                return Ok(None);
            }
            *held = true;
            Ok(Some(MockLockGuard {
                held: Rc::clone(&self.held),
            }))
        }
    }

    /// A loopback transport that feeds requests to a responder engine.
    ///
    /// Simulates two peers communicating: the initiator sends via this
    /// transport, which calls the responder engine's `handle_raw_request`.
    pub struct LoopbackTransport<'a> {
        responder: &'a SyncEngine<MockStorage, MockTransactionStore, MockLock>,
    }

    impl<'a> LoopbackTransport<'a> {
        pub fn new(responder: &'a SyncEngine<MockStorage, MockTransactionStore, MockLock>) -> Self {
            Self { responder }
        }
    }

    impl Transport for LoopbackTransport<'_> {
        fn exchange(&self, request_bytes: &[u8]) -> Result<Vec<u8>, BoxError> {
            self.responder
                .handle_raw_request(request_bytes)
                .map_err(|e: crate::SyncError| -> BoxError { e.to_string().into() })
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod integration_tests {
    use crate::SyncEngine;
    use crate::test_support::{
        LoopbackTransport, MockLock, MockStorage, MockTransactionStore, MockTransport,
    };
    use crate::traits::TransactionStore;
    use crate::types::{
        RecoveryAction, SyncOutcome, SyncResponse, TransactionRecord, TransactionState,
    };

    fn fingerprint(data: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let hash = Sha256::digest(data);
        format!("{hash:x}")
    }

    #[test]
    fn loopback_round_trip() {
        // Two peers start with the same data.
        let initiator_engine = SyncEngine::new(
            MockStorage::new(b"shared data"),
            MockTransactionStore::new(),
            MockLock::new(),
        );
        let responder_engine = SyncEngine::new(
            MockStorage::new(b"shared data"),
            MockTransactionStore::new(),
            MockLock::new(),
        );

        let transport = LoopbackTransport::new(&responder_engine);

        // Initiator modifies data.
        let result = initiator_engine.initiate(&transport, |_current| Ok(b"updated data".to_vec()));
        let outcome = result.unwrap();
        assert_eq!(outcome, SyncOutcome::Committed);

        // Both peers should now have the same updated data.
        assert_eq!(initiator_engine.storage.current_data(), b"updated data");
        assert_eq!(responder_engine.storage.current_data(), b"updated data");

        // No stale transactions.
        assert_eq!(initiator_engine.txn_store.count(), 0);
    }

    #[test]
    fn crash_recovery_round_trip() {
        // Simulate: initiator crashed after sending, before local commit.
        // The responder already committed the data.
        let initiator_engine = SyncEngine::new(
            MockStorage::new(b"old data"),
            MockTransactionStore::new(),
            MockLock::new(),
        );
        let responder_engine = SyncEngine::new(
            // Responder already has the new data (committed before initiator crash).
            MockStorage::new(b"new data"),
            MockTransactionStore::new(),
            MockLock::new(),
        );

        // Plant a stale "sent" transaction in the initiator's store.
        let record = TransactionRecord {
            id: "crashed-tx".to_string(),
            state: TransactionState::Sent,
            expected_fingerprint: fingerprint(b"old data"),
            new_content: b"new data".to_vec(),
        };
        initiator_engine.txn_store.persist_staged(&record).unwrap();
        initiator_engine.txn_store.mark_sent("crashed-tx").unwrap();
        *initiator_engine.txn_store.stale_ids.borrow_mut() = vec!["crashed-tx".into()];

        let transport = LoopbackTransport::new(&responder_engine);

        // Recovery should resend, get AlreadyDone, and commit locally.
        let actions = initiator_engine.recover(&transport).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions.first().unwrap(),
            &RecoveryAction::Resent(SyncOutcome::AlreadyDone)
        );

        // Initiator should now have the new data too.
        assert_eq!(initiator_engine.storage.current_data(), b"new data");
        assert_eq!(initiator_engine.txn_store.count(), 0);
    }

    #[test]
    fn initiator_runs_recovery_before_new_transaction() {
        // A stale transaction exists when a new initiate() is called.
        // The initiator should recover it first, then proceed.
        let initiator_engine = SyncEngine::new(
            MockStorage::new(b"base data"),
            MockTransactionStore::new(),
            MockLock::new(),
        );

        // Plant a stale staged transaction (will just be deleted).
        let record = TransactionRecord {
            id: "old-staged".to_string(),
            state: TransactionState::Staged,
            expected_fingerprint: fingerprint(b"ancient"),
            new_content: b"stale content".to_vec(),
        };
        initiator_engine.txn_store.persist_staged(&record).unwrap();
        *initiator_engine.txn_store.stale_ids.borrow_mut() = vec!["old-staged".into()];

        // Use a mock transport that returns Committed for the new transaction.
        let transport = MockTransport::responding_with(SyncResponse::Committed);

        let result = initiator_engine.initiate(&transport, |_current| Ok(b"new content".to_vec()));
        let outcome = result.unwrap();
        assert_eq!(outcome, SyncOutcome::Committed);

        // Storage should have the new content.
        assert_eq!(initiator_engine.storage.current_data(), b"new content");
        // Both the stale and the new transaction should be cleaned up.
        assert_eq!(initiator_engine.txn_store.count(), 0);
    }
}
