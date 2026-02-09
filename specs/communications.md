# Communications Protocol

## Purpose

A thin request-response transport over mTLS between exactly two
peers.

A secure, point-to-point messaging protocol. Application-agnostic:
it delivers bytes without interpreting their content.

Provides:

- **Mutual authentication** via TLS client certificates
- **Encryption** via TLS 1.3
- **Message framing** for arbitrary payloads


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


## Inbound Handling

When a peer connects:

1. TLS handshake
2. Transport receives the framed request
3. Transport calls the registered handler with the request
4. Handler returns a response
5. Transport sends the framed response, closes connection


## Wire Format

### Message Framing

```
+-----------------------------+
| Length (4 bytes, big-endian) |
+-----------------------------+
| Payload (Length bytes)       |
+-----------------------------+
```

- Length is the byte count of the payload (excludes the 4-byte
  length header)
- Maximum payload: 1 MiB. 
- The transport does not interpret payload contents

Note: There is nothing special about this specific maximum payload
value and it could be changed. It is merely a round number that seemed
plenty big while small enough that there should be no trouble
allocating, transmitting, receiving, and processing it.


## Authentication

- TLS 1.3, mutual authentication (mTLS)
- Self-signed certificates are expected
- Certificate pinning: each peer is configured with the exact
  certificate to expect from the other (see mtls-certificates.md)
- Certificate files reside at fixed paths under the configuration
  directory


## Timeouts

| Parameter           | Value      | Description                            |
|---------------------|------------|----------------------------------------|
| `connect_timeout`   | 30 seconds | TCP connection establishment           |
| `handshake_timeout` | 15 seconds | TLS handshake completion               |
| `request_timeout`   | 60 seconds | Full session: connect through response |

Note: There is nothing special about these timeout values and they
could be changed. There were merely sensible seeming values.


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
| Message too large     | Connection closed, error returned      |
| Invalid framing       | Connection closed, error returned      |


## Application Interface

TODO: This section is too terse, please give more explanation.

From the application's perspective, the transport exposes:

```
exchange(request) -> Result<response, TransportError>
listen(handler: fn(request) -> response)
```

**Outbound**: `exchange()` opens a session, sends the request, and
returns the response.

**Inbound**: `listen()` registers a handler. The transport calls it
for each authenticated peer connection, passing the request and
sending back the handler's response.

`TransportError` distinguishes: peer unreachable, TLS failure,
timeout, protocol error.

The application never deals with TCP, TLS, or framing directly.
