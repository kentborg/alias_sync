//! Inbound peer listener: accepts TLS connections and dispatches requests.
//!
//! Single-threaded accept loop appropriate for two-peer traffic.

use std::io::Write;
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use rustls::StreamOwned;

use crate::error::TransportError;
use crate::framing;
use crate::tls::TlsState;

/// How long to wait for `accept()` before checking the shutdown flag.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(1);

/// Read/write timeout for inbound connections (data phase).
const INBOUND_IO_TIMEOUT: Duration = Duration::from_secs(60);

/// Inbound TLS listener for peer connections.
///
/// Shares `Arc<RwLock<TlsState>>` with `PeerTransport` to support
/// live certificate rotation.
pub struct PeerListener {
    listener: TcpListener,
    tls_state: Arc<RwLock<TlsState>>,
}

impl PeerListener {
    /// Bind a TCP listener on the given address and associate it with TLS state.
    pub fn bind(
        addr: impl ToSocketAddrs,
        tls_state: Arc<RwLock<TlsState>>,
    ) -> Result<Self, TransportError> {
        let listener = TcpListener::bind(addr)?;
        // Set non-blocking mode is NOT what we want. Instead, we'll use
        // SO_RCVTIMEO via accept timeout to allow periodic shutdown checks.
        // TcpListener doesn't directly support accept timeout, but we can
        // set the socket to non-blocking temporarily or use set_nonblocking.
        // For simplicity, we accept in a loop with a short non-blocking check.
        listener.set_nonblocking(false).ok();
        Ok(Self {
            listener,
            tls_state,
        })
    }

    /// Accept and handle a single peer connection.
    ///
    /// Performs TLS handshake, reads one framed request, calls `handler`,
    /// writes the framed response, and closes the connection.
    ///
    /// Returns `Ok(())` on successful handling, or an error if something
    /// went wrong. Errors are typically logged and not fatal to the listener.
    pub fn accept_one(&self, handler: &dyn Fn(&[u8]) -> Vec<u8>) -> Result<(), TransportError> {
        let (tcp, peer_addr) = self.listener.accept()?;
        log::info!("accepted connection from {peer_addr}");

        // Get server config from TLS state.
        let server_config = {
            let state = self
                .tls_state
                .read()
                .map_err(|e| TransportError::Tls(format!("TLS state lock poisoned: {e}")))?;
            state.server_config()
        };

        let server_config = match server_config {
            Some(config) => config,
            None => {
                // Degraded mode: accept TCP then immediately close.
                log::warn!("degraded mode: closing connection from {peer_addr}");
                drop(tcp);
                return Ok(());
            }
        };

        Self::handle_connection(tcp, server_config, handler)
    }

    /// Run the accept loop until `shutdown` is set to true.
    ///
    /// Calls `handler` for each authenticated peer request.
    /// Logs and continues on individual connection errors.
    pub fn run(
        &self,
        handler: &dyn Fn(&[u8]) -> Vec<u8>,
        shutdown: &Arc<AtomicBool>,
    ) -> Result<(), TransportError> {
        // Set accept timeout so we periodically check the shutdown flag.
        self.listener
            .set_nonblocking(false)
            .map_err(TransportError::Io)?;

        while !shutdown.load(Ordering::Relaxed) {
            // Use a timeout-based approach: set SO_RCVTIMEO-equivalent
            // We'll briefly set nonblocking, try accept, then sleep if no connection.
            match self.try_accept_with_timeout() {
                Ok(Some((tcp, peer_addr))) => {
                    log::info!("accepted connection from {peer_addr}");

                    let server_config = {
                        let state = self.tls_state.read().map_err(|e| {
                            TransportError::Tls(format!("TLS state lock poisoned: {e}"))
                        })?;
                        state.server_config()
                    };

                    match server_config {
                        Some(config) => {
                            if let Err(e) = Self::handle_connection(tcp, config, handler) {
                                log::warn!("connection from {peer_addr} failed: {e}");
                            }
                        }
                        None => {
                            log::warn!("degraded mode: closing connection from {peer_addr}");
                            drop(tcp);
                        }
                    }
                }
                Ok(None) => {
                    // No connection within timeout, loop and check shutdown.
                }
                Err(e) => {
                    log::warn!("accept error: {e}");
                    // Brief sleep to avoid tight loop on persistent errors.
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }

        log::info!("listener shutting down");
        Ok(())
    }

    /// Try to accept a connection with a timeout.
    ///
    /// Returns `Ok(None)` if no connection arrived within the timeout.
    fn try_accept_with_timeout(
        &self,
    ) -> Result<Option<(TcpStream, std::net::SocketAddr)>, TransportError> {
        // Temporarily set nonblocking, try accept, restore blocking.
        self.listener.set_nonblocking(true).ok();
        let result = self.listener.accept();
        self.listener.set_nonblocking(false).ok();

        match result {
            Ok(conn) => Ok(Some(conn)),
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                // No pending connection. Sleep briefly and return None.
                std::thread::sleep(ACCEPT_TIMEOUT);
                Ok(None)
            }
            Err(e) => Err(TransportError::Io(e)),
        }
    }

    /// Handle a single TCP connection: TLS handshake, framed I/O, call handler.
    fn handle_connection(
        tcp: TcpStream,
        server_config: Arc<rustls::ServerConfig>,
        handler: &dyn Fn(&[u8]) -> Vec<u8>,
    ) -> Result<(), TransportError> {
        // Set I/O timeouts.
        tcp.set_read_timeout(Some(INBOUND_IO_TIMEOUT))
            .map_err(TransportError::Io)?;
        tcp.set_write_timeout(Some(INBOUND_IO_TIMEOUT))
            .map_err(TransportError::Io)?;

        let tls_conn = rustls::ServerConnection::new(server_config)
            .map_err(|e| TransportError::Tls(format!("TLS server connection: {e}")))?;

        let mut stream = StreamOwned::new(tls_conn, tcp);

        // Handshake happens on first I/O. Force it with a flush.
        stream
            .flush()
            .map_err(|e| TransportError::Tls(format!("TLS handshake: {e}")))?;

        // Read the framed request.
        let request = framing::read_frame(&mut stream)?;

        // Call the handler.
        let response = handler(&request);

        // Write the framed response.
        framing::write_frame(&mut stream, &response)?;

        // Clean shutdown (best-effort).
        stream.conn.send_close_notify();
        let _ = stream.flush();

        Ok(())
    }

    /// Get the local address this listener is bound to.
    pub fn local_addr(&self) -> Result<std::net::SocketAddr, TransportError> {
        self.listener.local_addr().map_err(TransportError::Io)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn bind_on_available_port() {
        use crate::tls::test_support::generate_test_cert;
        use crate::tls::{CertMaterial, TlsState};

        let server = generate_test_cert("server-a");
        let material =
            CertMaterial::from_pem(server.key_pem.as_bytes(), server.cert_pem.as_bytes(), None)
                .unwrap();
        let state = TlsState::from_material(&material).unwrap();
        let tls_state = Arc::new(RwLock::new(state));

        let listener = PeerListener::bind("127.0.0.1:0", tls_state).unwrap();
        let addr = listener.local_addr().unwrap();
        assert_ne!(addr.port(), 0);
    }
}
