# Code Layout

## Workspace Structure

A Cargo workspace with four crates: three libraries and one binary
crate that wires them together.

```
alias_sync_claude/
├── .cargo/
│   └── config.toml           # cross-compilation linker config
├── Cargo.toml                # workspace root + binary crate manifest
├── Justfile
├── README.md
│
├── specs/                    # design specifications (what to build)
├── docs/                     # project documentation (how we build it)
│   ├── development/          # planning docs
│   ├── code-layout.md
│   └── installation.md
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
│   │   ├── inject_deb_scripts.rs
│   │   ├── maintainer_scripts.rs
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
│       ├── deb_inject.rs
│       └── cert_watch.rs
│
├── packaging/
│   ├── alias_sync.service
│   ├── README.maintainer-scripts
│   └── scripts/              # build artifacts, not source
│       ├── postinst           # copy of maintainer_scripts binary
│       ├── prerm              # copy of maintainer_scripts binary
│       └── postrm             # copy of maintainer_scripts binary
│
├── tests/
│   └── binary_integration.rs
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
  `--base-path`, debug build safety.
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
- **deb_inject** -- finds `.deb` files in a directory, unpacks and
  repacks the control archive to inject compiled maintainer scripts.
  Used by the `inject_deb_scripts` binary.
- **cert_watch** -- polls certificate files, decides when to
  reload, calls into the communications crate. Implements the
  5s/30s backoff and never-downgrade policy.

### mock_commands (second binary target)

Multi-call binary at `src/bin/mock_commands.rs`. Simulates Postfix
tools (sendmail, postconf, postalias, postmap, postfix) and system
commands (adduser, deluser, getent, chown, chmod, systemctl) for
debug and testing environments. Dispatches on `argv[0]` via
symlinks. Shares constants and types with the postfix module.
Never included in the .deb package.

### maintainer_scripts (third binary target)

Multi-call binary at `src/bin/maintainer_scripts.rs`. Implements
the dpkg maintainer scripts (postinst, prerm, postrm) as compiled
Rust rather than shell scripts. Dispatches on `argv[0]`. Depends
only on the constants and installation modules -- does not link
TLS or sync protocol dependencies. The build process copies this
binary into `packaging/scripts/` as postinst, prerm, and postrm
before cargo-deb packages them. dpkg stores these independently
in `/var/lib/dpkg/info/`, so even the postrm survives package
removal. See deb-packaging.md.

### inject_deb_scripts (fourth binary target)

Build tool at `src/bin/inject_deb_scripts.rs`. After cargo-deb
produces a `.deb` package, this tool opens the archive, unpacks
the control tarball, adds the compiled `maintainer_scripts` binary
as postinst/prerm/postrm, and repacks it. This is necessary because
cargo-deb requires maintainer scripts to be valid UTF-8, which
compiled binaries are not. Uses the `deb_inject` module. Never
included in the `.deb` package itself.

### packaging/

The systemd service file, a README explaining the binary
maintainer scripts, and the `scripts/` directory which is
populated by the build process with copies of the compiled
`maintainer_scripts` binary. The files in `scripts/` are build
artifacts, not source files.


## Tests

- **Unit tests**: inside each library crate and in companion
  `_tests.rs` files for binary crate modules.
- **Integration tests** (tests/binary_integration.rs): spawn the
  actual binary with --base-path and mock commands. Single-instance
  tests (setup, pipe, new-alias, status, daemon lifecycle),
  two-instance tests (two daemons on localhost, real mTLS, real
  sync), installation tests (dpkg --root with fakeroot), and
  cross-architecture tests (arm64 binaries via qemu-user-static).
