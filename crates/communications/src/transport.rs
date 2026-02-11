//! Outbound peer transport implementing the `Transport` trait.
//!
//! Each call to `exchange()` opens a new TCP+TLS connection, sends one
//! framed request, reads one framed response, and closes the connection.

use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rustls::StreamOwned;
use rustls::pki_types::ServerName;
use sync_protocol::Transport;
use sync_protocol::error::BoxError;

use crate::error::TransportError;
use crate::framing;
use crate::tls::TlsState;

/// Timeout configuration for peer connections.
#[derive(Debug, Clone)]
pub struct Timeouts {
    /// TCP connection establishment timeout.
    pub connect: Duration,
    /// TLS handshake timeout (applied via TCP socket timeouts).
    pub handshake: Duration,
    /// Full request-response timeout after handshake.
    pub request: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(30),
            handshake: Duration::from_secs(15),
            request: Duration::from_secs(60),
        }
    }
}

/// Outbound transport to the peer server.
///
/// Implements `sync_protocol::Transport` by establishing a TLS 1.3 connection
/// for each exchange. Shares TLS state with `PeerListener` via
/// `Arc<RwLock<TlsState>>` to support live certificate rotation.
pub struct PeerTransport {
    peer_address: String,
    tls_state: Arc<RwLock<TlsState>>,
    timeouts: Timeouts,
}

impl PeerTransport {
    /// Create a new transport to the given peer address (host:port).
    pub fn new(peer_address: String, tls_state: Arc<RwLock<TlsState>>, timeouts: Timeouts) -> Self {
        Self {
            peer_address,
            tls_state,
            timeouts,
        }
    }

    /// Perform the TLS exchange, returning the response bytes.
    pub(crate) fn do_exchange(&self, request_bytes: &[u8]) -> Result<Vec<u8>, TransportError> {
        // 1. Read-lock TlsState, clone Arc<ClientConfig>, drop lock.
        let client_config = {
            let state = self
                .tls_state
                .read()
                .map_err(|e| TransportError::Tls(format!("TLS state lock poisoned: {e}")))?;
            state.client_config()
        };

        // 2. If None (degraded mode), fail immediately.
        let client_config = client_config.ok_or_else(|| {
            TransportError::PeerUnreachable("no peer certificate configured (degraded mode)".into())
        })?;

        // 3. Resolve address and connect with timeout.
        let addr = self
            .peer_address
            .to_socket_addrs()
            .map_err(|e| {
                TransportError::PeerUnreachable(format!(
                    "cannot resolve {}: {e}",
                    self.peer_address
                ))
            })?
            .next()
            .ok_or_else(|| {
                TransportError::PeerUnreachable(format!("no addresses for {}", self.peer_address))
            })?;

        let tcp = TcpStream::connect_timeout(&addr, self.timeouts.connect).map_err(|e| {
            TransportError::PeerUnreachable(format!("connect to {}: {e}", self.peer_address))
        })?;

        // 4. Set socket timeouts for the handshake phase.
        tcp.set_read_timeout(Some(self.timeouts.handshake))
            .map_err(|e| TransportError::Tls(format!("set handshake read timeout: {e}")))?;
        tcp.set_write_timeout(Some(self.timeouts.handshake))
            .map_err(|e| TransportError::Tls(format!("set handshake write timeout: {e}")))?;

        // 5. Create TLS client connection. We use "peer" as the server name
        //    since we verify by pinned certificate, not hostname.
        let server_name = ServerName::try_from("peer")
            .map_err(|e| TransportError::Tls(format!("server name: {e}")))?;
        let tls_conn = rustls::ClientConnection::new(client_config, server_name)
            .map_err(|e| TransportError::Tls(format!("TLS connection: {e}")))?;

        // 6. Wrap in StreamOwned -- handshake happens on first I/O.
        let mut stream = StreamOwned::new(tls_conn, tcp);

        // Force the handshake by writing nothing (flush triggers it).
        stream.flush().map_err(|e| {
            if is_timeout(&e) {
                TransportError::Timeout(format!("TLS handshake: {e}"))
            } else {
                TransportError::Tls(format!("TLS handshake: {e}"))
            }
        })?;

        // 7. Adjust timeouts for the data phase.
        stream
            .get_ref()
            .set_read_timeout(Some(self.timeouts.request))
            .map_err(TransportError::Io)?;
        stream
            .get_ref()
            .set_write_timeout(Some(self.timeouts.request))
            .map_err(TransportError::Io)?;

        // 8. Write request, read response.
        framing::write_frame(&mut stream, request_bytes)?;
        let response = framing::read_frame(&mut stream)?;

        // 9. Clean shutdown (best-effort).
        stream.conn.send_close_notify();
        let _ = stream.flush();

        Ok(response)
    }
}

impl Transport for PeerTransport {
    fn exchange(&self, request_bytes: &[u8]) -> Result<Vec<u8>, BoxError> {
        self.do_exchange(request_bytes)
            .map_err(|e| -> BoxError { e.to_string().into() })
    }
}

/// Check if an I/O error is a timeout (WouldBlock or TimedOut).
fn is_timeout(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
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
}
