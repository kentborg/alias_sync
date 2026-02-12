# mTLS Certificate Setup

## Overview

The two peers authenticate each other using mutual TLS with
self-signed certificates. Each server has its own key pair, and
each server is configured with its peer's exact certificate. There
is no certificate authority.

This is the simplest PKI arrangement that provides mutual
authentication and encryption for exactly two peers.


## Approach: Direct Certificate Pinning

Each server trusts exactly one peer certificate, identified by its
exact bytes. This is simpler and more secure than a CA-based
approach for two peers:

- No CA private key to protect, distribute, or compromise.
- No risk of a CA accidentally signing an unauthorized certificate.
- Trust is explicit: "I trust this specific certificate and no
  other."

The TLS library is configured with a custom verifier that checks
the presented certificate matches the pinned peer certificate. It
does not perform hostname or CA chain validation.


## Certificate Generation

Each server generates its own certificate independently. Use an EC
key (P-256) for a good balance of security and performance.

On server A:

```
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
  -keyout server.key -out server.crt \
  -days 3650 -nodes \
  -subj "/CN=alias-sync-server-a"
```

On server B, the same command with a different CN:

```
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
  -keyout server.key -out server.crt \
  -days 3650 -nodes \
  -subj "/CN=alias-sync-server-b"
```

Notes:

- `-days 3650` gives approximately a 10-year lifetime.
- `-nodes` means the private key is not encrypted with a
  passphrase. The key is protected by file permissions instead
  (the program needs to read it without human interaction).
- The CN is for human identification only (e.g., in log messages).
  The TLS verifier does not check it; trust is based on pinning
  the exact certificate.
- No Subject Alternative Name is needed. Since the verifier pins
  the certificate directly rather than checking names, SANs serve
  no purpose. If the TLS library warns about their absence, a SAN
  matching the CN can be added with
  `-addext "subjectAltName=DNS:alias-sync-server-a"`.

The CN is a free-form string (spaces and punctuation are legal),
but a simple hostname-style label is conventional and easiest to
type in the openssl command without quoting.


## File Layout

All certificate files reside under CONFIG_DIR
(`/etc/alias_sync/`), at fixed paths defined in the constants
module.

| File          | Contents                          |
|---------------|-----------------------------------|
| `server.key`  | This server's private key (PEM)   |
| `server.crt`  | This server's certificate (PEM)   |
| `peer.crt`    | The other server's certificate (PEM) |

Both servers use the same filenames. The contents differ:
server A's `peer.crt` is a copy of server B's `server.crt`, and
vice versa.


## File Permissions

```
-rw-------  server.key    (600, owner only)
-rw-r--r--  server.crt    (644, world-readable is fine)
-rw-r--r--  peer.crt      (644, world-readable is fine)
```

The private key must be readable only by the user the program runs
as. The certificates are public information.


## Certificate Exchange

After generating certificates on both servers, copy each server's
public certificate to the other server:

1. Copy server A's `server.crt` to server B's `peer.crt`
2. Copy server B's `server.crt` to server A's `peer.crt`

Use `scp`, a USB drive, or whatever out-of-band method is
available. The certificate is not secret, but you should verify it
arrived intact (the TLS handshake will fail if it didn't, so this
is self-checking).

The daemon can start without `peer.crt` (see Startup Validation
below). Certificate exchange can happen after the daemon is
running on both servers.


## TLS Library

Use `rustls` (not OpenSSL). This avoids a system dependency on
libssl and integrates naturally with Rust.

rustls does not natively support "trust this exact self-signed
certificate" without a custom verifier. The implementation needs a
`ServerCertVerifier` and `ClientCertVerifier` that:

1. Check that the peer presented exactly one certificate.
2. Compare it byte-for-byte against the pinned `peer.crt`.
3. Accept if it matches, reject otherwise.

This skips the normal certificate chain and hostname verification,
which are not meaningful for pinned self-signed certificates.


## Expiration Warning

The daemon checks certificate expiration dates on startup and logs
a warning if either certificate (own or peer) will expire within a
warning threshold. This check also runs periodically while the
daemon is running (e.g., daily, or on each connection attempt).

| Constant                  | Value   | Description                      |
|---------------------------|---------|----------------------------------|
| `cert_expiry_warn_days`   | 30 days | Warn when expiration is within this |

Warning level: `warn` in syslog. The message should include which
certificate is expiring, its CN, and the expiration date.

The program does not refuse to operate with an expired certificate.
An expired certificate that is pinned is still the correct
certificate. The warning is for the administrator to plan rotation,
not a security enforcement.


## Certificate Rotation

Rotation is rare with 10-year certificates but will eventually be
needed. No daemon restart is required -- the daemon detects file
changes and reloads automatically (see "Live Certificate
Reloading" below).

Procedure to rotate one server's certificate:

1. Generate a new key and certificate on the server being
   rotated. The typical sequence is `rm` the old files, then
   `mv` the new files into place.
2. Copy the new `server.crt` to the peer as `peer.crt` (again,
   `rm` then `mv`).
3. Both daemons detect the changes and reload. There will be a
   brief interruption while the files are being replaced.

Both servers must be updated before either can reconnect. There is
no way to do a rolling update because the old peer doesn't trust
the new certificate.

If both certificates need rotation (e.g., approaching the 10-year
mark on both), rotate them one at a time, or rotate both and
update both peers in quick succession.


## Startup Validation

On startup, the program validates:

- `server.key` exists, is readable, and parses as valid PEM.
- `server.crt` exists, is readable, and parses as valid PEM.
- `server.key` and `server.crt` form a matching key pair.
- Expiration check on `server.crt` (warning, not fatal).

If any of the above fails (except expiration), the program exits
with an error message identifying the problem. These files are
generated during package installation and their absence indicates
a real problem.

`peer.crt` is handled differently:

- If present: loaded, validated as PEM, expiration-checked
  (warning, not fatal), and used for normal operation.
- If absent: the daemon logs a warning ("Peer certificate not
  found at /etc/alias_sync/peer.crt -- waiting") and starts in
  degraded mode.

This allows the package to be installed and the daemon started on
both servers before certificates are exchanged. The expected flow
is: install on both servers, then copy each server's `server.crt`
to the other as `peer.crt`. Both daemons detect the file and
begin sync operations automatically.

While in degraded mode (no peer.crt), the daemon cannot connect
to or authenticate the peer. Sync operations are deferred. Alias
creation requests (via pipe or CLI) that require sync will fail
with a temporary error (EX_TEMPFAIL), telling Postfix to retry
later.


## Live Certificate Reloading

The daemon monitors all three certificate files for changes while
running. This serves two purposes: detecting the initial
appearance of `peer.crt` after installation, and detecting
certificate replacements during rotation.

The daemon periodically `stat()`s the three certificate files
and compares modification times against the last known values.
The poll interval depends on the daemon's current state:

| Constant                      | Value      | Description                          |
|-------------------------------|------------|--------------------------------------|
| `cert_poll_interval_degraded` | 5 seconds  | Poll interval when degraded          |
| `cert_poll_interval_healthy`  | 30 seconds | Poll interval when fully operational |

The faster degraded interval reflects that an administrator is
actively working on the problem (initial install, or
mid-rotation) and wants fast recovery. The healthy interval is
frugal -- three `stat()` calls every 30 seconds is negligible.

When any file's mtime has changed, or a file has appeared or
disappeared, the daemon attempts to reload:

1. Read all three files.
2. Validate: PEM parsing, key-cert pair match, expiration
   warnings. Key-cert match is verified by attempting to build a
   rustls `ServerConfig` with the key and cert; rustls rejects
   mismatched pairs, so no separate cryptographic check is needed.
3. If all three are present and valid: rebuild the TLS
   configuration and swap it in (via `Arc`). Log the reload at
   info level. Switch to healthy poll interval.
4. If `peer.crt` is missing but `server.key` and `server.crt`
   are valid: enter (or remain in) degraded mode. Log a warning.
   Switch to degraded poll interval.
5. If `server.key` or `server.crt` is missing or invalid (e.g.,
   key and cert don't match because only one has been replaced
   so far): log an error and keep the previous TLS configuration.
   Do not break a working configuration because of an in-progress
   replacement. Switch to degraded poll interval.

The key principle is: **never downgrade from a working TLS
configuration to a broken one**. If files are mid-replacement
(one file removed, new one not yet in place), the daemon
continues with the old configuration until the new set is
complete and consistent.

The typical file replacement sequence is `rm` followed by `mv`.
Between the `rm` and the `mv` the file is absent. The 5-second
degraded interval means recovery is fast once the new file is in
place. If the daemon catches the intermediate state (file
absent), rule 5 above keeps the existing TLS configuration safe.


## Updates to Other Specs

**configuration.md** section "mTLS Certificates": The file list
should be updated from "CA certificate, Server certificate, Server
private key" to "server.key, server.crt, peer.crt" as described
here. There is no CA.

**communications.md** section "Authentication": The phrase
"certificate (or CA)" in the pinning description can be narrowed
to just "certificate". There is no CA option.
