# Command-Line Interface

## Overview

The program is a single binary with a subcommand-based CLI using
`clap`. The mode of operation is determined by the subcommand:

- `pipe` -- invoked by Postfix to handle incoming alias-creation
  e-mails
- `new-alias` -- manual alias creation from the command line
- `daemon` -- run as the listening server for inbound sync requests
- `setup` -- initialize directories, certificates, and config
- `status` -- check peer connectivity and file consistency

All subcommands share a global `--base-path` option (see
runtime-config.md for path resolution details).


## Global Options

```
alias_sync [--base-path <PATH>] <SUBCOMMAND>
```

- `--base-path` (`-b`): Root for all file paths. Defaults to `/`.
  In debug builds, must be specified explicitly (see
  runtime-config.md section 4).


## Subcommands


### pipe

Invoked by Postfix via a pipe transport. Not intended for human
use.

```
alias_sync pipe --sasl-user <USER> --sender <ADDR> --recipient <ADDR>
```

The e-mail message is read from stdin.

Arguments (all required):

- `--sasl-user`: The SASL-authenticated username from Postfix queue
  metadata. Empty string if unauthenticated.
- `--sender`: Envelope sender address.
- `--recipient`: Envelope recipient address (the special
  alias-creation address).

Behavior:

1. Validate authentication (see email-authentication.md)
2. Parse e-mail from stdin (see email-format.md)
3. Check for alias conflicts (see application.md)
4. Run sync protocol to commit on both peers
5. On success: send confirmation e-mail
6. On failure: exit with appropriate code (see Exit Codes below)

Postfix master.cf configuration:

```
alias_handler  unix  -  n  n  -  -  pipe
    flags=F user=alias_sync
    argv=/usr/sbin/alias_sync pipe
    --sasl-user ${sasl_username}
    --sender ${sender}
    --recipient ${recipient}
```

Note the `pipe` subcommand inserted between the binary path and the
Postfix macro arguments compared to the example in
email-authentication.md.


### new-alias

Manual alias creation for users with shell access.

```
alias_sync new-alias <ALIAS> <DESTINATION> <DESCRIPTION>...
```

Positional arguments:

- `ALIAS`: The alias name (left-hand side). Single token, no
  whitespace.
- `DESTINATION`: The delivery target (right-hand side). A single
  username or multiple usernames separated by commas with no spaces
  (e.g., `kent` or `kent,bob,alice`).
- `DESCRIPTION`: All remaining arguments are joined with spaces to
  form the description stored in the metadata comment. No quoting
  needed for multi-word descriptions.

Example:

```
alias_sync new-alias kent-carrental kent Rental car at the airport
```

Creates:

```
# 2026-02-08 — Rental car at the airport
kent-carrental: kent
```

Behavior:

1. Check for alias conflicts
2. Run sync protocol to commit on both peers
3. Report result to terminal

No application-level authorization check is performed. OS-level
file permissions on the alias file and sync lock control who can
run the command. No `--sender` or identity argument is needed.

Note: The CLI has more capability than the pipe subcommand. The
pipe subcommand restricts users to creating aliases that deliver
to themselves (the authenticated SASL user). The CLI allows
creating aliases with any destination, because shell access to
the mail server implies greater trust. The implementation should
keep the alias-creation logic common but make the "recipient must
match caller" check specific to the pipe path.


### daemon

Run as the listening server for inbound sync requests from the
peer.

```
alias_sync daemon
```

No additional arguments. Configuration (listen port, peer address)
comes from the config file.

Behavior:

1. Load configuration
2. Write PID file
3. Start listening for inbound sync connections
4. Monitor transaction files for crash recovery (see
   application.md)
5. Monitor certificate files for live reloading (see
   mtls-certificates.md "Live Certificate Reloading")
6. Run until terminated by signal


### setup

Initialize the directory tree, certificates, configuration, and
alias file. Used by the `.deb` maintainer script binary and by developers setting
up debug environments. See deb-packaging.md for full context.

```
alias_sync setup [--listen-port <PORT>] [--peer-address <ADDR>]
```

Arguments (both optional):

- `--listen-port`: TCP port for the sync server. Defaults to
  8001 if provided on the command line. If omitted and stdin is
  a terminal, the user is prompted (with 8001 as default).
- `--peer-address`: host:port of the other server. If omitted
  and stdin is a terminal, the user is prompted (required, no
  default).

If arguments are omitted and stdin is not a terminal (e.g.,
called from a non-interactive script), the subcommand exits with
an error.

Behavior (all paths resolved via `--base-path`):

1. Create CONFIG_DIR (`/etc/alias_sync/`) if it doesn't exist.
2. Create VAR_LIB_DIR (`/var/lib/alias_sync/`) if it doesn't
   exist.
3. Write `config.toml` if it doesn't exist, using the provided
   or prompted values.
4. Generate `server.key` and `server.crt` if they don't exist
   (EC P-256, self-signed, 10-year lifetime, CN derived from
   hostname). See mtls-certificates.md.
5. Create empty `auto_aliases` file if it doesn't exist.
6. Run `postalias` on the alias file. Found via PATH, which
   has `{base_path}/usr/sbin` prepended at startup (see
   mock-commands.md).

Each step is idempotent: if the file or directory already exists,
it is left in place. This makes `setup` safe to run repeatedly.

The subcommand does NOT create Unix users, fix file ownership,
configure Postfix, or manage systemd. Those are system-level
operations handled by the maintainer script binary during
package installation. In debug environments they are unnecessary.

Files are created with ownership of the calling user. In
production, the maintainer script binary runs as root and fixes
ownership to the service user afterward. In debug, the developer
owns everything.


### status

Check configuration, certificates, peer connectivity, and alias file
consistency. Designed for installation verification and ongoing
health checks.

```
alias_sync status
```

No additional arguments. Uses the config file for peer address;
cert paths resolved via `--base-path` as usual.

Does NOT require the local daemon to be running. Reads files
directly and connects outbound to the peer. Read-only: no locks
acquired, no state changes.

Checks, in order:

1. **Config** -- config file readable, `listen_port` and
   `peer_address` present.
2. **Certificates** -- `server.key` and `server.crt` exist.
   `peer.crt` exists (missing = degraded, not fatal).
3. **Alias file** -- exists and readable; count entries; compute
   fingerprint.
4. **Peer** -- connect to `peer_address`, perform full mTLS
   handshake, send a status request, measure round-trip time.
5. **Consistency** -- compare local fingerprint to peer's reported
   fingerprint.

Output is human-readable, one line per check:

```
Config:       ok (/etc/alias_sync/config.toml)
Certificates: ok (peer.crt present)
Alias file:   ok (14 entries, fingerprint a3b8...)
Peer:         ok (server-b.example.com:8001, 45ms)
Consistency:  ok (fingerprints match)
```

With problems:

```
Config:       ok
Certificates: degraded (peer.crt missing)
Alias file:   ok (14 entries, fingerprint a3b8...)
Peer:         FAILED (connection refused)
Consistency:  unknown (peer unreachable)
```

Can be run during installation before the daemon is started.
Useful for verifying setup on each server.


## Exit Codes

### General (all subcommands)

- `0` -- Success.
- `1` -- General error (configuration, startup failure, etc.).

### pipe subcommand

Postfix interprets exit codes from `sysexits.h` to decide whether
to bounce (permanent failure) or defer (temporary failure, will
retry).

Silent drop (not an error from Postfix's perspective):

- `0` -- Unauthenticated message (empty SASL user). Silently
  dropped to prevent backscatter spam. See email-authentication.md.

Permanent failures (Postfix bounces the message):

- `65` (`EX_DATAERR`) -- Bad e-mail format, alias already exists,
  or other problem with the request itself.
- `69` (`EX_UNAVAILABLE`) -- Alias files have diverged between
  peers (mismatch). The request itself is valid but the service
  cannot process it until an administrator resolves the
  divergence.
- `77` (`EX_NOPERM`) -- Alias destination does not match
  authenticated user (pipe path only).

Temporary failures (Postfix defers and retries later):

- `75` (`EX_TEMPFAIL`) -- Peer unreachable or sync busy. These
  may resolve on their own.
- `70` (`EX_SOFTWARE`) -- Internal error, bug.

The distinction matters: a permanent failure tells the user their
request is wrong and won't succeed on retry. A temporary failure
tells Postfix to try again later.

### new-alias subcommand

- `0` -- Alias created on both peers.
- `1` -- Failure. Details printed to stderr.

The CLI does not use sysexits codes. Humans read the error message;
they don't need Postfix-style signal codes.


## Relationship to Other Specs

This spec supersedes the CLI struct definition in runtime-config.md
section 3. The flat `Cli` struct described there becomes a
top-level `Cli` with subcommands, with `--base-path` remaining a
global option. Runtime-config.md still governs path resolution,
debug build safety, and validation.

The master.cf example in email-authentication.md should be updated
to include the `pipe` subcommand in the argv line.


### setup exit codes

- `0` -- Setup complete (or already set up, all idempotent).
- `1` -- Failure (cannot create directory, cannot generate
  certificate, missing required argument in non-interactive
  mode, etc.). Details printed to stderr.

### status exit codes

- `0` -- All checks passed.
- `1` -- One or more checks failed. Details in the output.


## Future Subcommands

As the project grows (see application.md "Verbs" and email-format.md
"Future Verbs"), additional subcommands may be added:

- `delete-alias` -- remove an alias
- `modify-alias` -- change alias properties
- `list-aliases` -- query existing aliases

These follow the same pattern: parse arguments, check for
conflicts, run sync protocol, report results.
