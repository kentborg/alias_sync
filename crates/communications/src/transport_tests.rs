#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn default_timeouts() {
    let t = Timeouts::default();
    assert_eq!(t.connect, Duration::from_secs(30));
    assert_eq!(t.handshake, Duration::from_secs(15));
    assert_eq!(t.request, Duration::from_secs(60));
}

#[test]
fn exchange_degraded_returns_peer_unreachable() {
    use crate::tls::test_support::generate_test_cert;
    use crate::tls::{CertMaterial, TlsState};

    let server = generate_test_cert("server-a");
    let material =
        CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
            .unwrap();
    let state = TlsState::from_material(&material).unwrap();

    let transport = PeerTransport::new(
        "127.0.0.1:9999".into(),
        Arc::new(RwLock::new(state)),
        Timeouts::default(),
    );

    let err = transport.do_exchange(b"hello").unwrap_err();
    match err {
        TransportError::PeerUnreachable(msg) => {
            assert!(msg.contains("degraded"), "msg: {msg}");
        }
        other => panic!("expected PeerUnreachable, got: {other}"),
    }
}

#[test]
fn exchange_unreachable_peer() {
    use crate::tls::test_support::generate_test_cert;
    use crate::tls::{CertMaterial, TlsState};

    let server = generate_test_cert("server-a");
    let peer = generate_test_cert("server-b");
    let material = CertMaterial::from_pem(
        server.key_pem.as_bytes(),
        server.cert_pem.as_bytes(),
        Some(peer.cert_pem.as_bytes()),
    )
    .unwrap();
    let state = TlsState::from_material(&material).unwrap();

    let transport = PeerTransport::new(
        // Use a port that is almost certainly not listening.
        "127.0.0.1:1".into(),
        Arc::new(RwLock::new(state)),
        Timeouts {
            connect: Duration::from_secs(1),
            handshake: Duration::from_secs(1),
            request: Duration::from_secs(1),
        },
    );

    let err = transport.do_exchange(b"hello").unwrap_err();
    match err {
        TransportError::PeerUnreachable(_) => {}
        other => panic!("expected PeerUnreachable, got: {other}"),
    }
}
