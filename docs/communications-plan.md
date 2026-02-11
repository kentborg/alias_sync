# Communications Crate Implementation Plan

## Context

Phase 1, step 3 of 3 library crates. The communications crate provides
mTLS transport between exactly two peers. It implements `Transport` from
sync-protocol (outbound) and provides a `PeerListener` (inbound). It
accepts certificate material as PEM bytes -- it does not watch files or
decide when to reload (that's the binary crate's cert_watch module).

## Module Structure

```
crates/communications/src/
├── lib.rs          # module decls, re-exports
├── error.rs        # TransportError enum
├── framing.rs      # read_frame / write_frame (4-byte length prefix)
├── tls.rs          # CertMaterial, TlsState, custom pinned verifiers
├── transport.rs    # PeerTransport (implements Transport)
└── listener.rs     # PeerListener (inbound handler)
```

## Dependencies

**Add to workspace Cargo.toml `[workspace.dependencies]`:**
- `log = "0.4"`

**crates/communications/Cargo.toml:**
```toml
[dependencies]
rustls = { version = "0.23", default-features = false, features = ["ring", "std", "logging"] }
rustls-pemfile = "2"
x509-parser = "0.18"
thiserror = { workspace = true }
sync-protocol = { path = "../sync-protocol" }
log = { workspace = true }

[dev-dependencies]
rcgen = "0.14"
```

Key choices:
- `ring` crypto provider (not aws-lc-rs): simpler cross-compilation to aarch64
- No `tls12` feature: TLS 1.3 only, matching spec
- `x509-parser`: cert expiration date extraction
- `rcgen` (dev only): generate self-signed test certs

## Implementation Order (bottom-up)

### Step 1: Cargo.toml updates
- Add `log` to workspace dependencies
- Add all dependencies to communications/Cargo.toml

### Step 2: error.rs (~80 lines)

```rust
#[derive(Debug, Error)]
pub enum TransportError {
    PeerUnreachable(String),      // TCP connect failed/timeout
    CertificateMismatch(String),  // pinned cert check failed
    MessageTooLarge { size: usize, max: usize },
    InvalidFraming(String),       // bad length header, truncated
    Timeout(String),              // operation timed out
    Tls(String),                  // TLS error (not cert mismatch)
    Io(#[from] std::io::Error),
    InvalidCertMaterial(String),  // bad PEM, key mismatch
}
```

### Step 3: framing.rs (~150 lines)

- `MAX_PAYLOAD_SIZE: usize = 1_048_576` (1 MiB)
- `write_frame(writer: &mut dyn Write, payload: &[u8]) -> Result<(), TransportError>`
- `read_frame(reader: &mut dyn Read) -> Result<Vec<u8>, TransportError>`
- Format: 4-byte big-endian length + payload
- Tests with `Cursor<Vec<u8>>`: round-trip, max size, oversized, truncated

### Step 4: tls.rs (~400-500 lines, largest module)

**Public types:**

- `CertMaterial` -- parsed PEM cert/key material
  - `from_pem(server_key_pem, server_cert_pem, peer_cert_pem: Option)` -- parse PEM bytes
  - `server_expiry()` / `peer_expiry()` -- extract expiration via x509-parser
- `CertExpiry` -- CN, not_after string, days_remaining
- `TlsState` -- holds `Option<Arc<ClientConfig>>` + `Option<Arc<ServerConfig>>`
  - `from_material(material)` -- build rustls configs
  - `is_degraded()` -- true when peer_cert missing
  - `client_config()` / `server_config()` -- return the Arc'd configs

**Private: custom pinned-cert verifiers:**

- `PinnedServerCertVerifier` (client-side, verifies server we connect to):
  - `verify_server_cert`: byte-for-byte compare against pinned peer cert
  - Rejects intermediates, skips hostname/chain validation
  - Delegates signature verification to ring provider
- `PinnedClientCertVerifier` (server-side, verifies connecting client):
  - `verify_client_cert`: same byte comparison
  - `client_auth_mandatory() = true`
  - `root_hint_subjects() = &[]` (no CA hints)

**TLS config construction:**
- `ServerConfig::builder_with_provider(ring_provider).with_protocol_versions(&[TLS13]).with_client_cert_verifier(pinned_client_verifier).with_single_cert(chain, key)`
- `ClientConfig::builder_with_provider(ring_provider).with_protocol_versions(&[TLS13]).dangerous().with_custom_certificate_verifier(pinned_server_verifier).with_client_auth_cert(chain, key)`
- When peer_cert is None: both configs are None (degraded mode)

**Test helper (`#[cfg(test)] pub(crate) mod test_support`):**
- `generate_test_cert(cn) -> TestCertPair { cert_pem, key_pem }` using rcgen with EC P-256

### Step 5: transport.rs (~200 lines)

```rust
pub struct Timeouts {
    pub connect: Duration,     // default 30s
    pub handshake: Duration,   // default 15s
    pub request: Duration,     // default 60s
}

pub struct PeerTransport {
    peer_address: String,
    tls_state: Arc<RwLock<TlsState>>,
    timeouts: Timeouts,
}
```

`exchange()` flow:
1. Read-lock TlsState, clone `Arc<ClientConfig>`, drop lock
2. If None (degraded): return `PeerUnreachable`
3. `TcpStream::connect_timeout(addr, connect_timeout)`
4. Set TCP read/write timeouts for handshake phase
5. Create `rustls::ClientConnection` with `ServerName::try_from("peer")`
6. Wrap in `rustls::StreamOwned`, handshake completes on first I/O
7. Adjust timeouts for data phase
8. `write_frame` the request, `read_frame` the response
9. Return response bytes

### Step 6: listener.rs (~200 lines)

```rust
pub struct PeerListener {
    listener: TcpListener,
    tls_state: Arc<RwLock<TlsState>>,
}
```

- `bind(addr, tls_state)` -- bind TCP listener
- `accept_one(handler: &dyn Fn(&[u8]) -> Vec<u8>)` -- accept one connection, TLS handshake, read/write framed messages, call handler
- `run(handler, shutdown: Arc<AtomicBool>)` -- loop calling accept_one until shutdown, with accept timeout for checking shutdown flag

Single-threaded accept loop (appropriate for two-peer traffic).

### Step 7: lib.rs (~20 lines)
Module declarations and re-exports of public API.

### Step 8: Verify
- `just ci` -- all existing 132 tests + new communications tests pass
- Update docs/implementation-order.md to mark step 3 DONE

## TLS Config Swapping (for cert rotation)

`PeerTransport` and `PeerListener` share `Arc<RwLock<TlsState>>`.

- **On each connection:** read-lock, clone the `Arc<ClientConfig>` or `Arc<ServerConfig>`, drop lock (microseconds). Use cloned config for the connection.
- **On cert reload (binary crate's cert_watch):** build new CertMaterial + TlsState, write-lock, replace, drop lock.
- In-flight connections finish with old config. New connections use new config.
- Never-downgrade policy enforced by cert_watch (binary crate), not here.

## Degraded Mode

When `peer_cert_pem` is None:
- `CertMaterial.peer_cert = None`
- `TlsState`: both configs None, `is_degraded() = true`
- `PeerTransport::exchange()` returns `TransportError::PeerUnreachable`
- `PeerListener::accept_one()` accepts TCP then immediately closes
- Binary crate maps this to EX_TEMPFAIL (Postfix retries later)

## Test Strategy

1. **error.rs**: display messages, Error trait, From conversions
2. **framing.rs**: round-trip, empty payload, max size, oversized, truncated header/payload
3. **tls.rs**: PEM parsing (valid, invalid, degraded), key-pair mismatch (via TlsState), expiry extraction, verifier accept/reject logic
4. **transport.rs + listener.rs integration**: localhost round-trip with rcgen certs, wrong cert rejected, no client cert rejected, degraded mode fails, oversized message rejected
5. All tests use short timeouts (1-2s) for speed
