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
    fn persist_staged(&self, record: &TransactionRecord<Vec<u8>, String>) -> Result<(), BoxError> {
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
