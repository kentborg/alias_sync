# Code Layout

## Workspace Structure

A Cargo workspace with four crates: three libraries and one binary
crate that wires them together.

```
alias_sync_claude/
├── Cargo.toml                  # workspace root + binary crate manifest
├── Justfile
│
├── specs/                      # design specifications (what to build)
├── docs/                       # project documentation (how we build it)
│
├── crates/
│   ├── sync-protocol/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       └── lib.rs
│   ├── alias-file/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       └── lib.rs
│   └── communications/
│       ├── Cargo.toml
│       └── src/
│           └── lib.rs
│
├── src/
│   ├── main.rs
│   ├── lib.rs
│   ├── bin/
│   │   └── mock_commands.rs
│   └── modules/
│       ├── mod.rs
│       ├── cli.rs
│       ├── constants.rs
│       ├── runtime_config.rs
│       ├── email_format.rs
│       ├── email_auth.rs
│       ├── postfix.rs
│       ├── application.rs
│       ├── installation.rs
│       └── cert_watch.rs
│
├── packaging/
│   ├── alias_sync.service
│   └── scripts/
│       ├── postinst
│       ├── prerm
│       └── postrm
│
├── tests/
│   ├── integration/
│   ├── installation/
│   └── fixtures/
│
└── data/
    └── debug_filesystems/
        ├── server-a/
        └── server-b/
```


## Library Crates

### sync-protocol

Defines the transport and storage traits. Implements the sync
protocol: transaction state management, crash recovery, the
initiator flow and responder logic. Generic -- makes no mention
of aliases, e-mail, or files. Testable with in-memory channels
and mock storage.

### alias-file

Alias file parsing, writing, canonicalization, and fingerprinting.
Metadata serialization (comment lines with date and description).
Pure data manipulation, no I/O dependencies. Implements the storage
trait from sync-protocol.

### communications

mTLS transport layer. Implements the transport trait from
sync-protocol. Accepts certificate material as parameters -- does
not watch files nor make reload decisions. Testable on localhost
with self-signed certs generated in the test harness.


## Binary Crate (alias_sync)

### main.rs

Entry point and logging initialization (log crate with syslog
backend, mail facility). Parses global options and dispatches
to subcommands.

### Modules

- **cli** -- clap subcommand definitions and argument parsing.
- **constants** -- compile-time paths, timeouts, special addresses.
- **runtime_config** -- loads config.toml, resolves paths via
  --base-path, debug build safety.
- **email_format** -- parses incoming alias-creation e-mails,
  composes confirmation and error replies.
- **email_auth** -- SASL validation (authentication present,
  destination matches caller).
- **postfix** -- calls postconf, postalias, sendmail. Parses
  output. Postfix configuration guidance logic.
- **application** -- wires the library crates together. Alias
  creation flow, conflict detection, the daemon main loop.
- **installation** -- the Rust logic behind postinst, prerm,
  and postrm. User creation, ownership, systemd, Postfix
  guidance, purge cleanup.
- **cert_watch** -- polls certificate files, decides when to
  reload, calls into the communications crate. Implements the
  5s/30s backoff and never-downgrade policy.

### mock_commands (second binary target)

Multi-call binary at src/bin/mock_commands.rs. Simulates Postfix
tools (sendmail, postconf, postalias, postmap, postfix) and system
commands (adduser, deluser, getent, chown, chmod, systemctl) for
debug and testing environments. Dispatches on argv[0] via
symlinks. Shares constants and types with the postfix module.
Never included in the .deb package.

### packaging/

The systemd service file and three thin shell wrappers required
by dpkg. Each wrapper is approximately three lines and delegates
immediately to `alias_sync install --phase <phase>`. All real
logic lives in the installation module.


## Tests

- **Unit tests**: inside each library crate, testing their own
  logic.
- **Integration tests** (tests/integration/): spawn the actual
  binary with --base-path and mock commands. Single-instance
  tests (setup, pipe, new-alias, status, daemon lifecycle) and
  two-instance tests (two daemons on localhost, real mTLS, real
  sync).
- **Installation tests** (tests/installation/): run dpkg --root
  with the built .deb, verify postinst sequence via
  mock_commands.log.
- **Test fixtures** (tests/fixtures/): sample e-mails, sample
  alias files.
