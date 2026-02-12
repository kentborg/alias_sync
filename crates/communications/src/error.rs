//! Error types for the communications crate.

use std::fmt;

/// Errors that can occur during peer-to-peer transport operations.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// TCP connection to the peer failed or timed out.
    PeerUnreachable(String),

    /// The peer's certificate did not match the pinned certificate.
    CertificateMismatch(String),

    /// A message exceeded the maximum allowed payload size.
    MessageTooLarge { size: usize, max: usize },

    /// The framing protocol was violated (bad length header, truncated data).
    InvalidFraming(String),

    /// An operation timed out.
    Timeout(String),

    /// A TLS error that is not a certificate mismatch.
    Tls(String),

    /// An I/O error from the underlying TCP stream.
    Io(#[from] std::io::Error),

    /// The provided PEM certificate or key material is invalid.
    InvalidCertMaterial(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PeerUnreachable(msg) => write!(f, "peer unreachable: {msg}"),
            Self::CertificateMismatch(msg) => write!(f, "certificate mismatch: {msg}"),
            Self::MessageTooLarge { size, max } => {
                write!(
                    f,
                    "message too large: {size} bytes exceeds {max} byte limit"
                )
            }
            Self::InvalidFraming(msg) => write!(f, "invalid framing: {msg}"),
            Self::Timeout(msg) => write!(f, "timeout: {msg}"),
            Self::Tls(msg) => write!(f, "TLS error: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::InvalidCertMaterial(msg) => write!(f, "invalid certificate material: {msg}"),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "error_tests.rs"]
mod tests;
