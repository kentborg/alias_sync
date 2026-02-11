//! TLS configuration: certificate material, pinned-cert verifiers, TLS state.
//!
//! Builds rustls `ClientConfig` and `ServerConfig` using direct certificate
//! pinning (no CA). Supports degraded mode when the peer certificate is not
//! yet available.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::crypto::ring as ring_provider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::version::TLS13;
use rustls::{
    ClientConfig, DigitallySignedStruct, DistinguishedName, Error as RustlsError, ServerConfig,
    SignatureScheme,
};

use crate::error::TransportError;

/// Parsed certificate material ready for building TLS configurations.
///
/// Created from PEM-encoded bytes. Does not watch files or decide when to
/// reload -- that is the binary crate's `cert_watch` module.
#[derive(Debug)]
pub struct CertMaterial {
    server_cert_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    peer_cert: Option<CertificateDer<'static>>,
    server_cert_der: Vec<u8>,
}

/// Certificate expiration information.
#[derive(Debug, Clone)]
pub struct CertExpiry {
    /// The Common Name (CN) from the certificate subject.
    pub cn: String,
    /// The not-after date as a human-readable string (e.g., "2035-01-01 00:00:00 UTC").
    pub not_after: String,
    /// Days remaining until expiration (negative if expired).
    pub days_remaining: i64,
}

impl CertMaterial {
    /// Parse PEM-encoded certificate material.
    ///
    /// - `server_key_pem`: this server's private key
    /// - `server_cert_pem`: this server's certificate
    /// - `peer_cert_pem`: the peer's certificate (None for degraded mode)
    pub fn from_pem(
        server_key_pem: &[u8],
        server_cert_pem: &[u8],
        peer_cert_pem: Option<&[u8]>,
    ) -> Result<Self, TransportError> {
        // Parse server key
        let server_key = rustls_pemfile::private_key(&mut std::io::BufReader::new(server_key_pem))
            .map_err(|e| TransportError::InvalidCertMaterial(format!("server key: {e}")))?
            .ok_or_else(|| {
                TransportError::InvalidCertMaterial("no private key found in server key PEM".into())
            })?;

        // Parse server cert(s)
        let server_certs: Vec<CertificateDer<'static>> =
            rustls_pemfile::certs(&mut std::io::BufReader::new(server_cert_pem))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| TransportError::InvalidCertMaterial(format!("server cert: {e}")))?;

        if server_certs.is_empty() {
            return Err(TransportError::InvalidCertMaterial(
                "no certificate found in server cert PEM".into(),
            ));
        }

        let server_cert_der = server_certs
            .first()
            .map(|c| c.as_ref().to_vec())
            .unwrap_or_default();

        // Parse peer cert (optional)
        let peer_cert = if let Some(pem) = peer_cert_pem {
            let certs: Vec<CertificateDer<'static>> =
                rustls_pemfile::certs(&mut std::io::BufReader::new(pem))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| TransportError::InvalidCertMaterial(format!("peer cert: {e}")))?;
            let cert = certs.into_iter().next().ok_or_else(|| {
                TransportError::InvalidCertMaterial("no certificate found in peer cert PEM".into())
            })?;
            Some(cert)
        } else {
            None
        };

        Ok(Self {
            server_cert_chain: server_certs,
            server_key,
            peer_cert,
            server_cert_der,
        })
    }

    /// Extract expiration info for this server's certificate.
    pub fn server_expiry(&self) -> Result<CertExpiry, TransportError> {
        extract_expiry(&self.server_cert_der)
    }

    /// Extract expiration info for the peer's certificate.
    ///
    /// Returns `None` if no peer certificate is loaded (degraded mode).
    pub fn peer_expiry(&self) -> Result<Option<CertExpiry>, TransportError> {
        match &self.peer_cert {
            Some(cert) => extract_expiry(cert.as_ref()).map(Some),
            None => Ok(None),
        }
    }
}

/// Extract CN and expiration from a DER-encoded certificate.
fn extract_expiry(der: &[u8]) -> Result<CertExpiry, TransportError> {
    let (_, cert) = x509_parser::parse_x509_certificate(der)
        .map_err(|e| TransportError::InvalidCertMaterial(format!("x509 parse: {e}")))?;

    let cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|attr| attr.as_str().ok())
        .unwrap_or("<no CN>")
        .to_string();

    let not_after = cert.validity().not_after;
    let not_after_str = not_after.to_string();

    // Calculate days remaining. x509_parser's ASN1Time has .timestamp().
    let expiry_ts = not_after.timestamp();
    let now_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days_remaining = (expiry_ts - now_ts) / 86400;

    Ok(CertExpiry {
        cn,
        not_after: not_after_str,
        days_remaining,
    })
}

/// Holds built TLS client and server configurations.
///
/// When both configs are `None`, we are in degraded mode (peer cert unavailable).
/// Shared via `Arc<RwLock<TlsState>>` between `PeerTransport` and `PeerListener`.
pub struct TlsState {
    client_config: Option<Arc<ClientConfig>>,
    server_config: Option<Arc<ServerConfig>>,
}

impl TlsState {
    /// Build TLS configurations from parsed certificate material.
    ///
    /// If the peer certificate is absent, both configs are `None` (degraded mode).
    pub fn from_material(material: &CertMaterial) -> Result<Self, TransportError> {
        let peer_cert = match &material.peer_cert {
            Some(cert) => cert.clone(),
            None => {
                log::warn!("no peer certificate: starting in degraded mode");
                return Ok(Self {
                    client_config: None,
                    server_config: None,
                });
            }
        };

        let provider = Arc::new(ring_provider::default_provider());

        // Build server config (for inbound connections from peer)
        let pinned_client_verifier = Arc::new(PinnedClientCertVerifier {
            pinned_cert_der: peer_cert.as_ref().to_vec(),
            provider: Arc::clone(&provider),
        });

        let server_config = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])
            .map_err(|e| TransportError::Tls(format!("server protocol versions: {e}")))?
            .with_client_cert_verifier(pinned_client_verifier)
            .with_single_cert(
                material.server_cert_chain.clone(),
                material.server_key.clone_key(),
            )
            .map_err(|e| TransportError::Tls(format!("server config: {e}")))?;

        // Build client config (for outbound connections to peer)
        let pinned_server_verifier = Arc::new(PinnedServerCertVerifier {
            pinned_cert_der: peer_cert.as_ref().to_vec(),
            provider: Arc::clone(&provider),
        });

        let client_config = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&TLS13])
            .map_err(|e| TransportError::Tls(format!("client protocol versions: {e}")))?
            .dangerous()
            .with_custom_certificate_verifier(pinned_server_verifier)
            .with_client_auth_cert(
                material.server_cert_chain.clone(),
                material.server_key.clone_key(),
            )
            .map_err(|e| TransportError::Tls(format!("client config: {e}")))?;

        Ok(Self {
            client_config: Some(Arc::new(client_config)),
            server_config: Some(Arc::new(server_config)),
        })
    }

    /// True when the peer certificate is missing and TLS cannot be established.
    pub fn is_degraded(&self) -> bool {
        self.client_config.is_none()
    }

    /// Get the client TLS config for outbound connections (None in degraded mode).
    pub fn client_config(&self) -> Option<Arc<ClientConfig>> {
        self.client_config.clone()
    }

    /// Get the server TLS config for inbound connections (None in degraded mode).
    pub fn server_config(&self) -> Option<Arc<ServerConfig>> {
        self.server_config.clone()
    }
}

// ---------------------------------------------------------------------------
// Custom pinned-certificate verifiers
// ---------------------------------------------------------------------------

/// Client-side verifier: checks that the server we connect to presents
/// the exact pinned certificate (byte-for-byte DER comparison).
#[derive(Debug)]
struct PinnedServerCertVerifier {
    pinned_cert_der: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for PinnedServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        // Reject any intermediate certificates -- we expect a single self-signed cert.
        if !intermediates.is_empty() {
            return Err(RustlsError::General(
                "unexpected intermediate certificates".into(),
            ));
        }

        // Byte-for-byte comparison of the DER-encoded certificate.
        if end_entity.as_ref() != self.pinned_cert_der.as_slice() {
            return Err(RustlsError::General(
                "server certificate does not match pinned certificate".into(),
            ));
        }

        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Server-side verifier: checks that the connecting client presents
/// the exact pinned certificate (byte-for-byte DER comparison).
/// Client authentication is mandatory.
#[derive(Debug)]
struct PinnedClientCertVerifier {
    pinned_cert_der: Vec<u8>,
    provider: Arc<CryptoProvider>,
}

impl ClientCertVerifier for PinnedClientCertVerifier {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        // No CA hints -- we use direct pinning.
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, RustlsError> {
        if !intermediates.is_empty() {
            return Err(RustlsError::General(
                "unexpected intermediate certificates".into(),
            ));
        }

        if end_entity.as_ref() != self.pinned_cert_der.as_slice() {
            return Err(RustlsError::General(
                "client certificate does not match pinned certificate".into(),
            ));
        }

        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

// ---------------------------------------------------------------------------
// Test support: generate certificates with rcgen
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(crate) mod test_support {
    /// A generated test certificate and key pair (PEM-encoded).
    pub struct TestCertPair {
        pub cert_pem: String,
        pub key_pem: String,
    }

    /// Generate a self-signed EC P-256 certificate for testing.
    pub fn generate_test_cert(cn: &str) -> TestCertPair {
        let key_pair = rcgen::KeyPair::generate().expect("keygen failed");
        let mut params =
            rcgen::CertificateParams::new(vec!["localhost".to_string()]).expect("params failed");
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, cn);
        let cert = params.self_signed(&key_pair).expect("self-sign failed");
        TestCertPair {
            cert_pem: cert.pem(),
            key_pem: key_pair.serialize_pem(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tls::test_support::generate_test_cert;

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
        let err =
            CertMaterial::from_pem(b"not a pem", server.cert_pem.as_bytes(), None).unwrap_err();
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
        let err =
            CertMaterial::from_pem(server.key_pem.as_bytes(), b"not a pem", None).unwrap_err();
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
}
