#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn display_messages() {
    let err = TransportError::PeerUnreachable("connection refused".into());
    assert!(err.to_string().contains("connection refused"));

    let err = TransportError::CertificateMismatch("wrong cert".into());
    assert!(err.to_string().contains("wrong cert"));

    let err = TransportError::MessageTooLarge {
        size: 2_000_000,
        max: 1_048_576,
    };
    let msg = err.to_string();
    assert!(msg.contains("2000000"));
    assert!(msg.contains("1048576"));

    let err = TransportError::InvalidFraming("truncated header".into());
    assert!(err.to_string().contains("truncated header"));

    let err = TransportError::Timeout("connect timed out".into());
    assert!(err.to_string().contains("connect timed out"));

    let err = TransportError::Tls("handshake failed".into());
    assert!(err.to_string().contains("handshake failed"));

    let err = TransportError::InvalidCertMaterial("bad PEM".into());
    assert!(err.to_string().contains("bad PEM"));
}

#[test]
fn io_error_conversion() {
    let io_err = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe broke");
    let err: TransportError = io_err.into();
    assert!(err.to_string().contains("pipe broke"));
}

#[test]
fn error_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<TransportError>();
}
