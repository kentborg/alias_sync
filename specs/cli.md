# Command-Line Interface

## Overview

The program is a single binary with a subcommand-based CLI using
`clap`. The mode of operation is determined by the subcommand:

- `pipe` -- invoked by Postfix to handle incoming alias-creation
  e-mails
- `new-alias` -- manual alias creation from the command line
- `daemon` -- run as the listening server for inbound sync requests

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
    argv=/usr/local/sbin/alias_sync pipe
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

1. Verify authorization (group membership, per configuration.md)
2. Check for alias conflicts
3. Run sync protocol to commit on both peers
4. Report result to terminal

Authorization is based on the caller having appropriate group
membership on the system. No `--sender` or identity argument is
needed; the Unix process credentials are sufficient.

Note: The CLI intentionally has more capability than the pipe
subcommand. The pipe subcommand restricts users to creating
aliases that deliver to themselves (the authenticated user). The
CLI allows creating aliases with any destination, because shell
access and group membership imply greater trust. The
implementation should keep the alias-creation logic common but
make the "recipient must match caller" check specific to the pipe
path.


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
5. Run until terminated by signal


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
- `77` (`EX_NOPERM`) -- User not authorized.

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


## Future Subcommands

As the project grows (see application.md "Verbs" and email-format.md
"Future Verbs"), additional subcommands may be added:

- `delete-alias` -- remove an alias
- `modify-alias` -- change alias properties
- `list-aliases` -- query existing aliases
- `status` -- check daemon health, peer connectivity, file
  consistency

These follow the same pattern: parse arguments, check
authorization, run sync protocol, report results.
