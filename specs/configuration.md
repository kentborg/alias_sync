# Configuration Specification

## Overview

This document specifies all configuration for alias_sync: what goes in
the config file, what is a compile-time constant, what is derived at
runtime, and what comes from the OS. The goal is to keep the config
file minimal and put things where they naturally belong.

For how the config file is located and how paths are resolved via
`--base-path`, see `runtime-config.md`.


## Config File (`config.toml`)

Located at `{base_path}/etc/alias_sync/config.toml`. Parsed with
serde/toml. The `base_path` itself is a CLI argument, not in the
config file (chicken-and-egg problem; see `runtime-config.md`).

### Fields

| Field          | Type   | Required | Example                | Description                              |
|----------------|--------|----------|------------------------|------------------------------------------|
| `listen_port`  | u16    | yes      | `8001`                 | TCP port the sync server listens on      |
| `peer_address` | string | yes      | `"other.example:8001"` | host:port of the other server            |

### Example

```toml
listen_port = 8001
peer_address = "other.example.com:8001"
```

### Future Additions

- **Peer identity**: Some form of expected peer certificate identity
  (CN, fingerprint, etc.) may be added once the mTLS design is
  finalized. TBD.

TODO: Reconcile this with "mTLS Certificates" section.


## Fixed Paths (Constants)

These are not configurable. They live at fixed locations under
`CONFIG_DIR` or `VAR_LIB_DIR`, relocated by `--base-path`.


### mTLS Certificates

Stored under `CONFIG_DIR` (`/etc/alias_sync/`). See
`mtls-certificates.md` for generation and setup.

- `server.key` -- this server's private key
- `server.crt` -- this server's certificate
- `peer.crt` -- the other server's certificate

These files must be provisioned by the administrator. The program
does not generate them. Each server trusts its peer's exact
certificate (direct pinning, no CA).


### Alias File

At `ALIAS_FILE_PATH` (`/var/lib/alias_sync/auto_aliases`). See
`alias-file-format.md`.


### Transaction Files

Staged and sent files live under `VAR_LIB_DIR`
(`/var/lib/alias_sync/`). See `sync-protocol.md`.


### PID Files

- Server: `SERVER_PID_PATH` (`/var/run/alias_sync_server.pid`)
- Client: `CLIENT_PID_PATH` (`/var/run/alias_sync_client.pid`)


## Compile-Time Constants

These are hardcoded in the constants module. They could become
configurable later if needed, but start as constants to keep things
simple.


### Timeouts

| Constant           | Default    | Description                          |
|--------------------|------------|--------------------------------------|
| `connect_timeout`  | 30 seconds | TCP connection timeout to peer       |
| `request_timeout`  | 60 seconds | Full sync transaction timeout        |


### Retry and Backoff

| Constant               | Default   | Description                                    |
|------------------------|-----------|------------------------------------------------|
| initial retry interval | TBD       | First retry delay for stale sent files         |
| max retry interval     | 5 minutes | Maximum backoff interval (decays toward this)  |


### Admin Notification

| Constant        | Default      | Description                                   |
|-----------------|--------------|-----------------------------------------------|
| admin address   | `postmaster` | Recipient for error notifications (hash mismatches, irrecoverable failures) |


## Runtime-Derived Values

These are not configured anywhere. They come from the context of each
invocation.

TODO: Do we have any examples of these?


### Postfix Pipe Arguments

When invoked by Postfix to handle an alias-creation e-mail, the
program receives these as command-line arguments (expanded from
Postfix pipe macros):

- `--sasl-user` (`${sasl_username}`) -- the authenticated user
- `--sender` (`${sender}`) -- envelope sender
- `--recipient` (`${recipient}`) -- envelope recipient (the special
  address, e.g., `makeaddress@example.com`)

See `email-authentication.md` for the trust model.


### Confirmation E-mail Domain

Extracted from `--recipient` at runtime. If the request arrived at
`makeaddress@one-domain.com`, the confirmation goes to
`new-alias@one-domain.com`. Not a config item.


### Confirmation E-mail Sender

This is `postmaster@<confirmation e-mail domain>`. For example if the
confirmation e-mail domain were `one-domain.com`, it would be
`postmaster@one-domain.com`.


## OS-Level Configuration

### Authorization (Who Can Create Aliases)

TODO: Do we need this? Why not let any e-mail user create an e-mail
alias? The will need to be capable of sending a sasl e-mail to even
get this far, don't they?

Controlled by Unix group membership. If the SASL-authenticated user
is a member of the appropriate group, the request is authorized.

Initially, all authenticated users are authorized. The group-based
restriction is a future refinement. Both servers must have consistent
group membership.

NOTE: This may need to change. If group membership proves
insufficient (e.g., if finer-grained control is needed, or if the
SASL username namespace diverges from Unix usernames), an authorized
users list in the config file may be required.


### Postfix Tools

The following Postfix commands are expected to be on the program's
PATH:

- `postconf` -- used to query `alias_maps` for conflict detection
- `postalias` -- used to rebuild the alias database after changes

The program does not configure where these live.


## Per-Server Differences

The two servers are symmetric but each has its own `config.toml`.
The values that differ between servers:

- `listen_port` -- may differ if the servers use different ports
  (but typically the same)
- `peer_address` -- necessarily different (each points to the other)

Everything else (constants, cert paths, group membership) should be
identical on both servers.


IMPLEMENT: Some of the contents of this file are what is not a
configuration and why. We should affirmatively put that material where
it does belong, but once those places better exist. It is good to have
that material here for now.
