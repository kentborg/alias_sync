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
#[path = "test_support.rs"]
pub(crate) mod test_support;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "lib_tests.rs"]
mod integration_tests;
