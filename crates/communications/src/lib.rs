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

// ---------------------------------------------------------------------------
// Integration tests: full round-trip over localhost with rcgen certs
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod integration_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, RwLock};
    use std::time::Duration;

    use crate::error::TransportError;
    use crate::listener::PeerListener;
    use crate::tls::test_support::generate_test_cert;
    use crate::tls::{CertMaterial, TlsState};
    use crate::transport::{PeerTransport, Timeouts};

    fn short_timeouts() -> Timeouts {
        Timeouts {
            connect: Duration::from_secs(2),
            handshake: Duration::from_secs(2),
            request: Duration::from_secs(2),
        }
    }

    /// Set up a pair of TLS states: server-a and server-b know each other.
    fn make_peer_pair() -> (Arc<RwLock<TlsState>>, Arc<RwLock<TlsState>>) {
        let cert_a = generate_test_cert("server-a");
        let cert_b = generate_test_cert("server-b");

        let material_a = CertMaterial::from_pem(
            cert_a.key_pem.as_bytes(),
            cert_a.cert_pem.as_bytes(),
            Some(cert_b.cert_pem.as_bytes()),
        )
        .unwrap();
        let material_b = CertMaterial::from_pem(
            cert_b.key_pem.as_bytes(),
            cert_b.cert_pem.as_bytes(),
            Some(cert_a.cert_pem.as_bytes()),
        )
        .unwrap();

        let state_a = TlsState::from_material(&material_a).unwrap();
        let state_b = TlsState::from_material(&material_b).unwrap();

        (
            Arc::new(RwLock::new(state_a)),
            Arc::new(RwLock::new(state_b)),
        )
    }

    #[test]
    fn round_trip_echo() {
        let (state_a, state_b) = make_peer_pair();

        // Bind listener for server-b on a random port.
        let listener = PeerListener::bind("127.0.0.1:0", Arc::clone(&state_b)).unwrap();
        let addr = listener.local_addr().unwrap();

        // Run the listener in a background thread.
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            // Simple echo handler.
            listener.run(&|req: &[u8]| req.to_vec(), &shutdown_clone)
        });

        // Give the listener a moment to start.
        std::thread::sleep(Duration::from_millis(50));

        // Server-a connects and sends a message.
        let transport = PeerTransport::new(
            format!("127.0.0.1:{}", addr.port()),
            state_a,
            short_timeouts(),
        );

        let response = transport.do_exchange(b"hello peer").unwrap();
        assert_eq!(response, b"hello peer");

        // Shutdown.
        shutdown.store(true, Ordering::Relaxed);
        handle.join().expect("listener thread panicked").unwrap();
    }

    #[test]
    fn wrong_cert_rejected() {
        let cert_a = generate_test_cert("server-a");
        let cert_b = generate_test_cert("server-b");
        let cert_c = generate_test_cert("server-c"); // unknown cert

        // Server-b knows server-a.
        let material_b = CertMaterial::from_pem(
            cert_b.key_pem.as_bytes(),
            cert_b.cert_pem.as_bytes(),
            Some(cert_a.cert_pem.as_bytes()),
        )
        .unwrap();
        let state_b = Arc::new(RwLock::new(TlsState::from_material(&material_b).unwrap()));

        // Server-c tries to connect to server-b, but server-b doesn't know server-c.
        let material_c = CertMaterial::from_pem(
            cert_c.key_pem.as_bytes(),
            cert_c.cert_pem.as_bytes(),
            Some(cert_b.cert_pem.as_bytes()),
        )
        .unwrap();
        let state_c = Arc::new(RwLock::new(TlsState::from_material(&material_c).unwrap()));

        let listener = PeerListener::bind("127.0.0.1:0", Arc::clone(&state_b)).unwrap();
        let addr = listener.local_addr().unwrap();

        // Accept in a thread so it doesn't block.
        let handle = std::thread::spawn(move || {
            let _ = listener.accept_one(&|req: &[u8]| req.to_vec());
        });

        std::thread::sleep(Duration::from_millis(50));

        let transport = PeerTransport::new(
            format!("127.0.0.1:{}", addr.port()),
            state_c,
            short_timeouts(),
        );

        // The handshake should fail because server-b rejects server-c's cert.
        let err = transport.do_exchange(b"hello").unwrap_err();
        // Should be a TLS error (cert mismatch at the TLS level).
        match err {
            TransportError::Tls(_) | TransportError::Io(_) => {
                // Expected -- the TLS handshake fails.
            }
            other => panic!("expected TLS or IO error, got: {other}"),
        }

        handle.join().expect("listener thread panicked");
    }

    #[test]
    fn degraded_mode_exchange_fails() {
        let cert_a = generate_test_cert("server-a");
        let material_a = CertMaterial::from_pem(
            cert_a.key_pem.as_bytes(),
            cert_a.cert_pem.as_bytes(),
            None, // no peer cert
        )
        .unwrap();
        let state_a = Arc::new(RwLock::new(TlsState::from_material(&material_a).unwrap()));

        let transport = PeerTransport::new("127.0.0.1:9999".into(), state_a, short_timeouts());

        let err = transport.do_exchange(b"hello").unwrap_err();
        match err {
            TransportError::PeerUnreachable(msg) => {
                assert!(msg.contains("degraded"), "msg: {msg}");
            }
            other => panic!("expected PeerUnreachable, got: {other}"),
        }
    }

    #[test]
    fn oversized_message_rejected_by_sender() {
        let (state_a, state_b) = make_peer_pair();

        let listener = PeerListener::bind("127.0.0.1:0", Arc::clone(&state_b)).unwrap();
        let addr = listener.local_addr().unwrap();

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);
        let handle =
            std::thread::spawn(move || listener.run(&|req: &[u8]| req.to_vec(), &shutdown_clone));

        std::thread::sleep(Duration::from_millis(50));

        let transport = PeerTransport::new(
            format!("127.0.0.1:{}", addr.port()),
            state_a,
            short_timeouts(),
        );

        // Create an oversized payload (just over 1 MiB).
        let big = vec![0u8; crate::framing::MAX_PAYLOAD_SIZE + 1];
        let err = transport.do_exchange(&big).unwrap_err();
        match err {
            TransportError::MessageTooLarge { size, max } => {
                assert_eq!(size, crate::framing::MAX_PAYLOAD_SIZE + 1);
                assert_eq!(max, crate::framing::MAX_PAYLOAD_SIZE);
            }
            other => panic!("expected MessageTooLarge, got: {other}"),
        }

        shutdown.store(true, Ordering::Relaxed);
        handle.join().expect("listener thread panicked").unwrap();
    }

    #[test]
    fn multiple_sequential_exchanges() {
        let (state_a, state_b) = make_peer_pair();

        let listener = PeerListener::bind("127.0.0.1:0", Arc::clone(&state_b)).unwrap();
        let addr = listener.local_addr().unwrap();

        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_clone = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            // Handler that uppercases the request.
            listener.run(
                &|req: &[u8]| req.iter().map(|b| b.to_ascii_uppercase()).collect(),
                &shutdown_clone,
            )
        });

        std::thread::sleep(Duration::from_millis(50));

        let transport = PeerTransport::new(
            format!("127.0.0.1:{}", addr.port()),
            state_a,
            short_timeouts(),
        );

        // Each exchange opens a new connection.
        let r1 = transport.do_exchange(b"first").unwrap();
        assert_eq!(r1, b"FIRST");

        let r2 = transport.do_exchange(b"second").unwrap();
        assert_eq!(r2, b"SECOND");

        let r3 = transport.do_exchange(b"third").unwrap();
        assert_eq!(r3, b"THIRD");

        shutdown.store(true, Ordering::Relaxed);
        handle.join().expect("listener thread panicked").unwrap();
    }
}
