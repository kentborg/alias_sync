# Communications Protocol

## Purpose

A secure, point-to-point messaging protocol between exactly two
servers. Application-agnostic: it delivers JSON messages without
interpreting their content.

Provides:

- **Mutual authentication** via TLS client certificates
- **Encryption** via TLS 1.3
- **Message framing** for discrete JSON payloads
- **Session exclusion**: at most one exchange in progress at a time

## Peers

Exactly two peers in a symmetric arrangement. Each peer:

- Runs a TLS listener on a configured port
- Knows the other peer's address and expected certificate
- Can initiate outbound connections or accept inbound ones

## Sessions

A **session** is one TCP connection during which exactly one
request-response exchange occurs:

1. TCP connect
2. TLS 1.3 handshake with mutual certificate verification
3. Initiator sends one framed message (the request)
4. Responder sends one framed message (the response)
5. Connection closes

## Session Exclusion

Each peer permits at most one active session at a time, whether
inbound or outbound. The exclusion lock is acquired before any
connection activity and released when the session ends.

- **Outbound attempt while locally busy**: fails immediately
- **Inbound connection while locally busy**: complete the TLS
  handshake (to authenticate the peer), send a busy rejection
  frame, close

If both peers attempt to initiate simultaneously, both may see the
other as busy. Both callers receive an error. Natural retry timing
resolves this.

## Wire Format

### Message Framing

```
+-----------------------------+
| Length (4 bytes, big-endian) |
+-----------------------------+
| JSON payload (Length bytes)  |
+-----------------------------+
```

- Length is the byte count of the JSON payload (excludes the
  4-byte length header)
- Payload must be valid UTF-8 and valid JSON
- Maximum payload: 1 MiB

### Busy Rejection

When the responder is busy, it sends a single framed message
after the TLS handshake:

```json
{"status": "busy"}
```

Then closes the connection. This is distinguishable from "peer
unreachable" (TCP failure) and "certificate rejected" (TLS
failure).

## Authentication

- TLS 1.3, mutual authentication (mTLS)
- Self-signed certificates are expected
- Certificate pinning: each peer is configured with the exact
  certificate (or CA) to expect from the other
- Certificate files reside at fixed paths under the configuration
  directory

## Timeouts

| Parameter         | Value       | Description                              |
|-------------------|-------------|------------------------------------------|
| connect_timeout   | 30 seconds  | TCP connection establishment             |
| handshake_timeout | 15 seconds  | TLS handshake completion                 |
| request_timeout   | 60 seconds  | Full session: connect through response   |

## Configuration

| Setting      | Source      | Description                   |
|--------------|-------------|-------------------------------|
| listen_port  | config.toml | TCP port for the listener     |
| peer_address | config.toml | host:port of the other peer   |

Certificate paths are fixed by convention, not configurable.

## Error Conditions

| Condition             | Observable As                          |
|-----------------------|----------------------------------------|
| Peer unreachable      | TCP connect timeout or refusal         |
| Certificate mismatch  | TLS handshake failure                  |
| Peer busy             | Received busy rejection frame          |
| Locally busy          | Outbound request rejected immediately  |
| Message too large     | Connection closed, error returned      |
| Invalid framing       | Connection closed, error returned      |

## Application Interface

From the application's perspective, the transport exposes:

```
connect_and_exchange(request) -> Result<response, TransportError>
listen(handler: fn(request) -> response)
```

`TransportError` distinguishes: peer unreachable, peer busy,
locally busy, TLS failure, timeout, protocol error.

The application never deals with TCP, TLS, or framing directly.
