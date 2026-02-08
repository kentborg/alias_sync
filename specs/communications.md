# Communications Protocol

## Purpose

A thin request-response transport over mTLS, with an exclusive
lock the application can hold wider than a single exchange.

A secure, point-to-point messaging protocol between exactly two
servers. Application-agnostic: it delivers bytes without interpreting
their content.

Provides:

- **Mutual authentication** via TLS client certificates
- **Encryption** via TLS 1.3
- **Message framing** for arbitrary payloads
- **Exclusive lock**: at most one exchange in progress at a time, with
  application control over the exclusion window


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


## Exclusive Lock

The transport provides an exclusive lock that the application can hold
wider than a single session. This coordinates both local and remote
exclusion: while the lock is held, no inbound sessions are accepted.


### Outbound (application-initiated)

1. Application calls `acquire_exclusive()`, receiving a guard
2. Application does local work (e.g., prepares data) while holding the
   guard -- inbound connections are rejected during this time
3. Application calls `guard.exchange(request)` to open a session, send
   a request, and receive a response
4. Application does more local work (e.g., commits results)
5. Application releases the guard (lock released, inbound connections
   accepted again)

If `acquire_exclusive()` fails, the lock is already held (either by a
local outbound operation or by an active inbound handler).  This is
reported as "locally busy."


### Inbound (peer-initiated)

When the lock is free and a peer connects:

1. Transport acquires the lock
2. TLS handshake
3. Transport receives the framed request
4. Transport calls the application's handler with the request
5. Handler returns a response
6. Transport sends the framed response, closes connection
7. Transport releases the lock

When the lock is held and a peer connects:

1. TLS handshake (to authenticate the peer)
2. Transport sends a busy rejection frame
3. Connection closes


### Simultaneous Attempts

If both peers attempt to acquire their locks and connect at the
same time, both may see the other as busy. Both callers receive
an error. Natural retry timing resolves this.


## Wire Format

### Message Framing

```
+------------------------------+
| Length (4 bytes, big-endian) |
+------------------------------+
| JSON payload (Length bytes)  |
+------------------------------+
```

- Length is the byte count of the JSON payload (excludes the
  4-byte length header)
- Payload must be valid UTF-8 and valid JSON
- Maximum payload: 1 MiB


### Busy Rejection

When the responder is busy, it sends a single framed message after the
TLS handshake:

```json
{"status": "busy"}
```

Then closes the connection. This is distinguishable from "peer
unreachable" (TCP failure) and "certificate rejected" (TLS failure).


## Authentication

- TLS 1.3, mutual authentication (mTLS)
- Self-signed certificates are expected
- Certificate pinning: each peer is configured with the exact
  certificate (or CA) to expect from the other
- Certificate files reside at fixed paths under the configuration
  directory


## Timeouts

| Parameter           | Value      | Description                            |
|---------------------|------------|----------------------------------------|
| `connect_timeout`   | 30 seconds | TCP connection establishment           |
| `handshake_timeout` | 15 seconds | TLS handshake completion               |
| `request_timeout`   | 60 seconds | Full session: connect through response |


## Configuration

| Setting        | Source      | Description                 |
|----------------|-------------|-----------------------------|
| `listen_port`  | config.toml | TCP port for the listener   |
| `peer_address` | config.toml | host:port of the other peer |

Certificate paths are fixed by convention, not configurable.


## Error Conditions

| Condition             | Observable As                          |
|-----------------------|----------------------------------------|
| Peer unreachable      | TCP connect timeout or refusal         |
| Certificate mismatch  | TLS handshake failure                  |
| Peer busy             | Received busy rejection frame          |
| Locally busy          | `acquire_exclusive()` fails            |
| Message too large     | Connection closed, error returned      |
| Invalid framing       | Connection closed, error returned      |


## Application Interface

From the application's perspective, the transport exposes:

```
acquire_exclusive() -> Result<Guard, TransportError>
Guard.exchange(request) -> Result<response, TransportError>
Guard.release()  // or implicit on drop

listen(handler: fn(request) -> response)
```

`TransportError` distinguishes: peer unreachable, peer busy, locally
busy, TLS failure, timeout, protocol error.

The application never deals with TCP, TLS, or framing directly.
