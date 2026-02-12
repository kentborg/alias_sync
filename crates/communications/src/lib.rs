//! mTLS transport layer for peer-to-peer sync.
//!
//! Accepts certificate material as parameters -- does not watch files
//! nor make reload decisions.

pub mod error;
pub mod framing;
pub mod listener;
pub mod tls;
pub mod transport;

pub use error::TransportError;
pub use framing::{MAX_PAYLOAD_SIZE, read_frame, write_frame};
pub use listener::PeerListener;
pub use tls::{CertExpiry, CertMaterial, TlsState};
pub use transport::{PeerTransport, Timeouts};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
#[path = "lib_tests.rs"]
mod integration_tests;
