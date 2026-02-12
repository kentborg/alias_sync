#![allow(clippy::unwrap_used)]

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
