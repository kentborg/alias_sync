#![allow(clippy::unwrap_used)]

use super::*;
use crate::tls::test_support::{generate_expired_cert, generate_test_cert};

#[test]
fn parse_valid_material() {
    let server = generate_test_cert("server-a");
    let peer = generate_test_cert("server-b");
    let material = CertMaterial::from_pem(
        server.key_pem.as_bytes(),
        server.cert_pem.as_bytes(),
        Some(peer.cert_pem.as_bytes()),
    )
    .unwrap();

    assert!(material.peer_cert.is_some());
}

#[test]
fn parse_degraded_mode() {
    let server = generate_test_cert("server-a");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();

    assert!(material.peer_cert.is_none());
}

#[test]
fn parse_empty_key_pem_fails() {
    let server = generate_test_cert("server-a");
    let err = CertMaterial::from_pem(b"not a pem", server.cert_pem.as_bytes(), None).unwrap_err();
    match err {
        TransportError::InvalidCertMaterial(msg) => {
            assert!(msg.contains("key"), "msg: {msg}");
        }
        other => panic!("expected InvalidCertMaterial, got: {other}"),
    }
}

#[test]
fn parse_empty_cert_pem_fails() {
    let server = generate_test_cert("server-a");
    let err = CertMaterial::from_pem(server.key_pem.as_bytes(), b"not a pem", None).unwrap_err();
    match err {
        TransportError::InvalidCertMaterial(msg) => {
            assert!(
                msg.contains("cert") || msg.contains("certificate"),
                "msg: {msg}"
            );
        }
        other => panic!("expected InvalidCertMaterial, got: {other}"),
    }
}

#[test]
fn server_expiry_extraction() {
    let server = generate_test_cert("test-server");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();

    let expiry = material.server_expiry().unwrap();
    assert_eq!(expiry.cn, "test-server");
    // rcgen default validity is reasonable -- days_remaining should be positive
    assert!(
        expiry.days_remaining > 0,
        "days_remaining: {}",
        expiry.days_remaining
    );
}

#[test]
fn peer_expiry_extraction() {
    let server = generate_test_cert("server-a");
    let peer = generate_test_cert("server-b");
    let material = CertMaterial::from_pem(
        server.key_pem.as_bytes(),
        server.cert_pem.as_bytes(),
        Some(peer.cert_pem.as_bytes()),
    )
    .unwrap();

    let expiry = material.peer_expiry().unwrap().unwrap();
    assert_eq!(expiry.cn, "server-b");
    assert!(expiry.days_remaining > 0);
}

#[test]
fn peer_expiry_none_in_degraded() {
    let server = generate_test_cert("server-a");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();

    assert!(material.peer_expiry().unwrap().is_none());
}

#[test]
fn expired_server_cert_has_negative_days() {
    let server = generate_expired_cert("expired-server");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();

    let expiry = material.server_expiry().unwrap();
    assert_eq!(expiry.cn, "expired-server");
    assert!(
        expiry.days_remaining < 0,
        "expected negative days_remaining for expired cert, got: {}",
        expiry.days_remaining
    );
}

#[test]
fn expired_peer_cert_has_negative_days() {
    let server = generate_test_cert("server-a");
    let peer = generate_expired_cert("expired-peer");
    let material = CertMaterial::from_pem(
        server.key_pem.as_bytes(),
        server.cert_pem.as_bytes(),
        Some(peer.cert_pem.as_bytes()),
    )
    .unwrap();

    let expiry = material.peer_expiry().unwrap().unwrap();
    assert_eq!(expiry.cn, "expired-peer");
    assert!(
        expiry.days_remaining < 0,
        "expected negative days_remaining for expired cert, got: {}",
        expiry.days_remaining
    );
}

#[test]
fn tls_state_from_full_material() {
    let server = generate_test_cert("server-a");
    let peer = generate_test_cert("server-b");
    let material = CertMaterial::from_pem(
        server.key_pem.as_bytes(),
        server.cert_pem.as_bytes(),
        Some(peer.cert_pem.as_bytes()),
    )
    .unwrap();

    let state = TlsState::from_material(&material).unwrap();
    assert!(!state.is_degraded());
    assert!(state.client_config().is_some());
    assert!(state.server_config().is_some());
}

#[test]
fn tls_state_degraded_when_no_peer() {
    let server = generate_test_cert("server-a");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();

    let state = TlsState::from_material(&material).unwrap();
    assert!(state.is_degraded());
    assert!(state.client_config().is_none());
    assert!(state.server_config().is_none());
}
