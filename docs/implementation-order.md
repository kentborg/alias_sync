# Implementation Order

A living document tracking what gets built when and why. The
early steps are concrete; later steps get hazier and will sharpen
as we go. Entries are updated as work progresses.


## Phase 1: Standalone Libraries — DONE

These three library crates have no dependencies on each other.
They can be built in any order. Each is fully testable in
isolation.

Phase 2 can be started while phase 1 is still in progress, and maybe
should be to put some reality on this project. And to get into .deb as
soon as possible so we can start running in a real-ish environment as
soon as possible.


### 1. alias-file crate — DONE (a497624, bf47df4)

Parsing, writing, canonicalization, fingerprinting of the alias
file format. Metadata serialization. Implements the storage trait
from sync-protocol (or defines its interface to be wired later).

Why first: it's pure data manipulation, the simplest to get
right, and it gives us real data to feed into sync protocol
tests.

Completed: 7 source files (error.rs, types.rs, validate.rs,
fingerprint.rs, normalize.rs, parse.rs, serialize.rs), 75 tests.
Parse is lenient (accepts any Postfix syntax), validate is strict
(RFC 5321). Round-trip property: parse -> serialize -> parse
produces identical AliasFile. Parser refactored from index-based
to Peekable iterator.

### 2. sync-protocol crate — DONE

Transport and storage traits. The full protocol: initiator flow,
responder logic, transaction state, crash recovery, collision
handling. All tested with in-memory transport and mock storage.

Why early: it's the hardest distributed systems logic. Thorough
isolated testing here prevents the worst class of bugs.

Completed: 7 source files (error.rs, types.rs, traits.rs, codec.rs,
responder.rs, initiator.rs, recovery.rs), plus SyncEngine struct and
test_support mocks in lib.rs. 35 tests covering all protocol paths:
responder (committed, already-done, mismatch, busy, storage errors,
critical check-order), initiator (all outcomes, lock busy, prepare
failure, transport error cleanup, local commit failure), recovery
(staged deletion, sent resend variants), and integration tests
(loopback round-trip, crash recovery round-trip, recovery-before-new-
transaction). Four traits (Transport, SyncStorage, TransactionStore,
SyncLock) for other crates to implement.

### 3. communications crate — DONE

mTLS transport implementing the transport trait from
sync-protocol. Accepts certificate material as parameters.
Tested on localhost with self-signed certs.

Completed: 5 source files (error.rs, framing.rs, tls.rs, transport.rs,
listener.rs), 29 tests. Uses rustls with ring crypto provider, TLS 1.3
only, direct certificate pinning (no CA). Custom PinnedServerCertVerifier
and PinnedClientCertVerifier do byte-for-byte DER comparison. Supports
degraded mode (no peer cert) and live TLS config swapping via
Arc<RwLock<TlsState>>. Integration tests exercise real mTLS round-trips
on localhost with rcgen-generated certs: echo, uppercase transform,
wrong cert rejection, degraded mode, oversized message rejection,
multiple sequential exchanges.


## Phase 2: Skeleton Binary and Packaging

### 4. Constants module + stub CLI — DONE (a1a24ac)

Compile-time constants (paths, timeouts, addresses). Clap
subcommand structure. The setup subcommand with enough
implementation to create directories, generate certificates,
write config, create the alias file, and call postalias.

Completed: 4-crate workspace scaffolded, module structure in
place per code-layout.md, constants module and stub CLI exist.
Setup subcommand implementation landed as part of step 6
(installation module). Constants and CLI continue to evolve as
new features are added.

### 5. mock_commands binary — DONE

The multi-call mock binary and debug filesystem symlinks.
Needed before the .deb can be tested.

Completed: single-file implementation at src/bin/mock_commands.rs
with all 11 mock commands (sendmail, postconf, postalias, postmap,
postfix, adduser, deluser, getent, chown, chmod, systemctl).
Dispatches on argv[0], logs all invocations to
{base_path}/var/log/mock_commands.log, mimics real command console
output. `just setup-mocks` creates symlinks and directories in
both debug filesystem trees.

### 6. .deb packaging — DONE (b6a77a7, 3d18514)

The installation module (postinst/prerm/postrm logic in Rust),
the `maintainer_scripts` binary target, the systemd service
file, cargo-deb configuration. Exercise the full install/upgrade/purge lifecycle
with dpkg --root and mock commands.

Why early: installation is hard to get right. Exercising it
continuously from this point forward means each new feature is
tested in a realistic installed environment.

Completed: installation module (run_setup, generate_self_signed_cert,
postinst/prerm/postrm logic, Postfix guidance prompts),
maintainer_scripts binary target dispatching on argv[0],
cargo-deb configuration, systemd service file. inject_deb_scripts
binary post-processes the .deb to inject compiled maintainer
scripts (cargo-deb can't handle non-UTF-8 scripts). Justfile
build-deb recipe builds the .deb and injects scripts. Still
pending: dpkg --root install testing, cross-compilation toolchain.

### 7. Runtime config — PARTIALLY DONE (16f9ea2, 7a8bced)

Config.toml loading, path resolution via --base-path, debug
build safety. Now testable in the installed environment from
the previous step.

Done so far: validation logic, BASE_PATH_ENV wiring, 22 tests
covering path resolution, permission checks, debug-build safety
guard, both server-a and server-b filesystem instances. Still
pending: integration test for debug-build safety guard (TODO in
runtime_config.rs).


## Phase 3: Application Wiring

This is where the picture gets hazier. The general shape:

- Postfix module (calling postconf/postalias/sendmail, Postfix
  configuration guidance)
- E-mail format module (parsing requests, composing replies)
- E-mail authentication module (SASL validation)
- Certificate watching module (file polling, reload decisions)
- Application module tying everything together
- Real implementations of pipe, new-alias, daemon, status
  subcommands

The order within this phase depends on what we learn during
phases 1 and 2. The two-instance integration tests (two daemons
on localhost with real mTLS and real sync) are the capstone --
they exercise the full stack.


## Not Yet Scheduled

- Cross-compilation toolchain (arm64 for Raspberry Pi 4)
- Production deployment to the two mail servers
