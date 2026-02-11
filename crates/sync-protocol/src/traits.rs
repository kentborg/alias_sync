//! Traits that other crates implement to plug into the sync protocol.

use serde::{Serialize, de::DeserializeOwned};
use std::fmt::Debug;

use crate::error::BoxError;
use crate::types::TransactionRecord;

/// Raw byte transport for exchanging sync messages with the peer.
///
/// The communications crate implements this with mTLS.
/// Tests use an in-memory mock.
pub trait Transport {
    /// Send `request_bytes` to the peer and return the response bytes.
    fn exchange(&self, request_bytes: &[u8]) -> Result<Vec<u8>, BoxError>;
}

/// Application-specific data storage.
///
/// The binary crate wraps alias-file to implement this.
pub trait SyncStorage {
    /// Opaque data type. The protocol passes it around without interpretation.
    type Data: Clone + Eq + Debug + Serialize + DeserializeOwned;

    /// Opaque fingerprint type, comparable for equality.
    ///
    /// Same data must always produce the same fingerprint.
    type Fingerprint: Clone + Eq + Debug + Serialize + DeserializeOwned;

    /// Read the current data in canonical form.
    fn read(&self) -> Result<Self::Data, BoxError>;

    /// Compute a fingerprint of the given data.
    fn fingerprint(&self, data: &Self::Data) -> Result<Self::Fingerprint, BoxError>;

    /// Replace the current data and perform any post-write actions.
    fn write(&self, data: &Self::Data) -> Result<(), BoxError>;
}

/// Persistent storage for transaction records (crash recovery).
///
/// The binary crate implements this with files on disk.
/// Generic over the data type `D` and fingerprint type `F` used by
/// the storage layer.
pub trait TransactionStore<D, F> {
    /// Persist a new transaction in Staged state.
    fn persist_staged(&self, record: &TransactionRecord<D, F>) -> Result<(), BoxError>;

    /// Transition a transaction from Staged to Sent.
    fn mark_sent(&self, id: &str) -> Result<(), BoxError>;

    /// Load a transaction by ID.
    fn load(&self, id: &str) -> Result<Option<TransactionRecord<D, F>>, BoxError>;

    /// Delete a transaction record.
    fn delete(&self, id: &str) -> Result<(), BoxError>;

    /// List all stale transactions (owned by dead processes).
    ///
    /// Returns transaction IDs. The implementation determines staleness
    /// (e.g., the owning PID is no longer running).
    fn list_stale(&self) -> Result<Vec<String>, BoxError>;
}

/// Exclusive lock preventing concurrent sync operations.
///
/// The binary crate implements this with flock(2).
pub trait SyncLock {
    /// The guard type returned when the lock is acquired.
    type Guard;

    /// Try to acquire the lock without blocking.
    ///
    /// Returns `Ok(Some(guard))` if acquired, `Ok(None)` if already held,
    /// or `Err` on unexpected failure.
    fn try_acquire(&self) -> Result<Option<Self::Guard>, BoxError>;
}
