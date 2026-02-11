# Testing Strategy

## Philosophy

This program has an unusual correctness goal: it should work
correctly the first time it runs, including the first time it
is installed. Testing must be thorough enough to justify that
confidence.

We have three layers of testing, each catching different classes
of bugs:

1. **Unit tests** -- fast, isolated, catch logic errors in
   individual modules.
2. **Integration tests** -- exercise the program as a whole,
   catch interaction bugs between modules and with external
   commands.
3. **Installation tests** -- exercise the `.deb` maintainer
   scripts and the setup subcommand, catch installation
   sequencing errors.

The mock commands system (see mock-commands.md) makes layers 2
and 3 possible on a development machine without Postfix or
system services.


## Naming Convention

The package name originates in Cargo.toml and must never be
hardcoded. Code blocks below use `<PKG_NAME>` as a placeholder
where the package name (currently `alias_sync`) appears in test
expectations, command invocations, and pseudocode. Test code
must derive the name from `env!("CARGO_PKG_NAME")` or the
constants module. See also deb-packaging.md "Package Metadata"
for `<CONFIG_DIR>` and `<VAR_LIB_DIR>`.


## Unit Tests

### Alias file round-tripping

Parse an alias file, write it back, parse the result. The two
parses must produce identical in-memory structures. This is the
single most important property to test because the alias file is
the persistent shared state between the two servers.

Cases:
- Empty file
- File with only conforming entries (metadata + alias)
- File with legacy entries (alias lines without metadata comments)
- Mixed: some entries with metadata, some without
- Entries near the 5k UTF-8 character comment limit
- Alias names with hyphens, dots, digits
- Multi-target aliases (`alias: user1,user2,user3`)
- Whitespace edge cases (trailing spaces, blank lines between
  entries)

### Metadata serialization

The comment-line metadata format (`# YYYY-MM-DD — description`)
must serialize and deserialize cleanly. Test:
- Descriptions with special characters (quotes, backslashes,
  em-dashes)
- Empty description
- Date formatting (always YYYY-MM-DD, never locale-dependent)
- Future extensibility: unknown fields after a second separator
  are preserved, not discarded

### E-mail format parsing

The pipe subcommand reads an e-mail from stdin and extracts the
alias request. Real e-mails have surprising structure. Test with:
- Minimal valid request (simplest possible e-mail)
- Multipart MIME (the request is in the text/plain part)
- Missing or malformed headers
- Extra whitespace, blank lines, unusual line endings (CRLF, bare
  LF)
- Non-ASCII in description (UTF-8)
- E-mail that doesn't match the expected format at all (should
  reject cleanly)

Capture a few real e-mails from the production servers as test
fixtures to supplement hand-crafted inputs.

### E-mail authentication

The SASL validation logic is security-critical. Test:
- Valid SASL user, alias destination matches user -> accept
- Empty SASL user (unauthenticated) -> silent drop (exit 0)
- Alias destination doesn't match SASL user -> reject (the
  new alias must deliver to the authenticated user)

### Alias conflict detection

Given a set of existing alias files (ours and Postfix's other
alias files), detect whether a proposed alias name conflicts.
Test:
- No conflict (name is new)
- Conflict in our own file
- Conflict in another Postfix alias file
- Case sensitivity (Postfix aliases are case-insensitive on the
  left-hand side)

### Configuration parsing

- Valid minimal config (just listen_port and peer_address)
- Missing required fields
- Invalid port (0, negative, > 65535)
- Invalid peer_address (no port, no host)
- Unknown fields (should be ignored, not rejected -- forward
  compatibility)

### Sync protocol transactions

The sync protocol (sync.md) specifies an in-memory transport
interface, so the sync engine can be tested with in-memory
channels instead of real mTLS connections. This makes
transaction tests fast and deterministic.

**Every response type:**
- Committed: normal successful sync
- AlreadyDone: responder already has this content (crash
  recovery resend)
- Busy: responder is handling another transaction
- Mismatch: data has diverged between peers
- Error: storage or other failure on responder

**Exclusive lock behavior:**
- Outbound transaction holds lock from read through commit
- Inbound request while lock held -> Busy response
- Lock attempt while lock held -> locally busy error
- Lock is in-memory, free after process restart

**Transaction file lifecycle:**
- Staged file created before send
- Staged -> sent transition before network activity
- Sent file removed after successful commit
- Sent file removed after Mismatch or Error response
- Staged file removed on pre-send failure

**Crash recovery (stale transaction files):**
- Stale staged file (owning PID dead): delete, no resend
  needed (never reached peer)
- Stale sent file (owning PID dead): resend to peer. If
  Committed -> local commit. If AlreadyDone -> local commit.
  If Mismatch -> report divergence.
- Recovery runs under the lock

**Initiator error handling by phase:**
- Failure before transaction file: lock released, error
  reported, nothing on disk
- Failure after staging, before send: transaction file removed,
  lock released
- Failure after send: transaction file left for crash recovery,
  lock released
- Local commit failure after responder committed: divergence
  (same as Mismatch)

**Collision scenarios (in-memory transport makes these
deterministic):**
- Two outbound transactions from the same process: lock
  prevents the second
- Inbound request during outbound transaction: lock held,
  Busy returned
- Outbound attempt during inbound handling: lock held,
  locally busy

### mTLS security

We claim strong security via mutual TLS with pinned self-signed
certificates. The TLS layer must be tested, not just assumed
correct. Using in-memory or localhost connections with test
certificates:

- Valid pinned certificates on both sides -> connection succeeds
- Peer presents a certificate we haven't pinned -> rejected
- Peer presents no client certificate -> rejected
- Our server.key doesn't match our server.crt -> startup failure
- Expired certificate -> depends on validation policy (document
  and test whichever we choose)
- Self-signed CA cert (not the specific pinned cert) -> rejected

### Certificate file watching

The mtls-certificates.md spec defines detailed polling behavior.
Test with real files in a temp directory:

- Missing peer.crt at startup -> degraded mode, 5s poll interval
- peer.crt appears -> detected within one poll, go healthy,
  switch to 30s poll
- peer.crt removed while healthy -> old config stays active
  (never-downgrade rule)
- peer.crt replaced via rm-then-mv -> brief absence doesn't
  downgrade, new cert picked up
- server.key and server.crt replaced -> detected and reloaded
- Corrupted certificate file -> old config stays active
- All three files replaced simultaneously -> reloaded as a set

### Pipe subcommand exit codes

Postfix relies on specific exit codes to decide bounce vs. defer
vs. silent drop. Each code path needs a dedicated test:

- Exit 0: unauthenticated message (empty SASL user), silently
  dropped
- Exit 65 (EX_DATAERR): bad e-mail format, alias already exists
- Exit 69 (EX_UNAVAILABLE): alias files have diverged between
  peers
- Exit 75 (EX_TEMPFAIL): peer unreachable, sync busy
- Exit 77 (EX_NOPERM): alias destination doesn't match SASL user
- Exit 70 (EX_SOFTWARE): internal error

Getting one wrong means lost mail or backscatter spam.

### Storage write rollback

application.md specifies that if postalias fails after writing
the alias file, the write is rolled back (previous file
restored). Test:

- postalias succeeds -> new alias file and .db in place
- postalias fails (mock returns non-zero) -> previous alias file
  restored, error reported
- Write to temp file fails (e.g., disk full simulation via
  permissions) -> original file untouched

### CLI access

The new-alias subcommand has no application-level authorization
check. OS-level file permissions on the alias file and sync lock
control access. No specific test is needed; permission errors
surface as normal I/O failures.

### Communications protocol

Message encoding and decoding:
- Round-trip: encode a message, decode it, compare
- Oversized message (beyond payload limit)
- Truncated message
- Invalid message type


## Integration Tests

These run the actual binary (debug build) with `--base-path`
pointing to a temporary directory. Mock commands are on PATH.

### Single-instance tests

**Setup subcommand:**
- Creates correct directory tree (CONFIG_DIR, VAR_LIB_DIR)
- Generates valid certificates (parseable, correct key type)
- Writes valid config file (parseable, correct values)
- Creates empty alias file
- Calls postalias (verify in mock_commands.log)
- Is idempotent: run twice, same result, no errors on second run

**Pipe subcommand:**
- Feed a valid request e-mail on stdin with correct SASL args.
  Verify: alias file updated, postalias called, confirmation
  e-mail captured in mock sendmail spool.
- Feed an unauthenticated e-mail (empty SASL user). Verify:
  exit 0, no alias created, no reply sent, nothing in
  mock_commands.log.
- Feed a malformed e-mail. Verify: appropriate exit code, no
  alias created.

**CLI new-alias subcommand:**
- Create an alias. Verify alias file content and postalias call.
- Try to create a duplicate. Verify rejection.

**Status subcommand:**
- With all files present: reports ok.
- With peer.crt missing: reports degraded.
- With config missing: reports error.

**Daemon lifecycle:**
- Daemon creates PID file on startup, removes it on clean
  shutdown.
- Starting a second daemon while one is running -> fails
  (PID file conflict).
- SIGTERM -> graceful shutdown (finish any in-progress
  transaction, then exit).
- Stale PID file from a dead process -> daemon starts
  successfully (detects PID is not alive).

### Two-instance tests

Run server-a and server-b on localhost using separate
`--base-path` directories. This is the most important
integration test because it exercises mTLS, the sync protocol,
and transaction coordination together.

**Full lifecycle:**
1. Setup both instances.
2. Start both daemons (degraded mode, no peer.crt).
3. Exchange certificates (copy server.crt -> peer.crt).
4. Both daemons detect peer.crt and go healthy (within 5
   seconds).
5. Create an alias on A via the pipe subcommand.
6. Verify the alias appears on B.
7. Verify postalias was called on both instances.
8. Verify the confirmation e-mail was sent.

**Certificate rotation:**
1. From a healthy two-instance state, regenerate server-a's
   certificates.
2. Copy the new server.crt to server-b as peer.crt.
3. Verify both daemons detect the change and re-establish
   communication.

**Peer unreachable:**
1. Start only server-a.
2. Attempt alias creation.
3. Verify temporary failure exit code (75, EX_TEMPFAIL).
4. Start server-b.
5. Retry alias creation, verify success.

**Concurrent pipe invocations (same server):**
1. Start two pipe subcommand processes simultaneously on
   server-a.
2. One should succeed, the other should get a pidlock
   contention error (temporary failure, Postfix retries later).

**Simultaneous initiation (both servers):**
1. From a healthy two-instance state, trigger alias creation
   on A and B at the same time.
2. Each server tries to send to the other. One succeeds, the
   other gets a Busy response.
3. The Busy side reports a temporary failure (Postfix retries).
4. Retry the failed side. Verify success.
5. Both aliases exist on both servers.

**Alias file divergence:**
1. Manually edit one server's alias file to create a mismatch.
2. Attempt alias creation.
3. Verify exit code 69 (EX_UNAVAILABLE) indicating divergence.

**Inbound request during outbound transaction:**
1. Start an alias creation on A (which will send to B).
2. While that transaction is in flight, trigger a creation on
   B (which tries to send to A).
3. A's daemon is holding the lock for the outbound transaction,
   so B's request to A gets a Busy response.
4. A's transaction completes successfully.
5. B retries and succeeds.

**Crash recovery -- sent file:**
1. Create a stale sent transaction file in server-a's
   VAR_LIB_DIR (simulating a crash after sending to B but
   before local commit).
2. Start server-a's daemon.
3. Daemon detects the stale sent file, resends to B.
4. B responds AlreadyDone (it already committed on the
   original request).
5. A commits locally. Both servers are consistent.

**Crash recovery -- staged file:**
1. Create a stale staged transaction file (simulating a crash
   before sending).
2. Start the daemon.
3. Daemon detects the stale staged file and deletes it (never
   reached the peer, safe to discard).

**Multiple aliases in sequence:**
1. Create 5 aliases on A, one at a time.
2. Verify all 5 appear on B, in order.
3. Verify alias file fingerprints match on both servers.
4. Verify postalias was called 5 times on each server (check
   mock_commands.log).

**Rapid sequential requests:**
1. Send alias creation requests to A in quick succession
   (simulating multiple users or Postfix retries).
2. Most succeed; some may get Busy. None should produce
   corrupt state.
3. After all complete, alias files are consistent.


## Installation Tests

These run `dpkg --root=...` with the built `.deb` package.
Requires mock command symlinks in the debug tree (see
mock-commands.md).

### First install

1. Build the `.deb` with `cargo deb`.
2. Install into both debug roots with `dpkg --root=...`.
3. Verify `mock_commands.log` contains, in order:
   - `getent passwd <PKG_NAME>` (user existence check)
   - `adduser --system --group ... <PKG_NAME>`
   - `postalias` (called by the setup subcommand)
   - `chown` and `chmod` calls for each expected file
   - `postconf -h` queries for Postfix guidance
   - `postmap` for transport file
   - `postfix reload`
   - `systemctl daemon-reload`
   - `systemctl enable <PKG_NAME>`
   - `systemctl start <PKG_NAME>`
4. Verify all expected files exist in the debug root.
5. Verify config.toml has correct values.
6. Verify certificates were generated.

### Idempotent reinstall

1. Install a second time into the same root.
2. Verify no errors.
3. Verify existing files were not overwritten (setup subcommand
   skips existing files).

### Upgrade

1. Install version N.
2. Install version N+1 over it.
3. Verify `mock_commands.log` shows the upgrade path:
   `systemctl daemon-reload`, `systemctl restart`.
4. Verify config and certificates were not touched.

### Purge

1. Install, then remove and purge.
2. Verify cleanup: config, certs, alias file, and .db removed.
3. Verify `deluser --system <PKG_NAME>` was called.
4. Verify Postfix cleanup guidance was printed.


## Test Infrastructure

### mock_commands.log parsing

A shared module (usable by both the test suite and the mock
binary itself) that parses `mock_commands.log` into a structured
list of `(command, arguments)` entries. Tests use this to assert
on the sequence and content of external command calls.

### Mock mail spool

The mock `sendmail` writes captured e-mails to files under
`{base_path}<VAR_LIB_DIR>/mock_mail/`. Tests read these
files to verify e-mail content: correct recipient, subject,
body, headers.

### Test fixtures

Stored under `tests/fixtures/`:

- `valid_request.eml` -- minimal valid alias creation e-mail
- `multipart_request.eml` -- MIME multipart version
- `malformed_request.eml` -- wrong format
- `no_sasl.eml` -- e-mail body for unauthenticated test
- `real_captured.eml` -- real e-mail(s) captured from production
  servers, sanitized
- `sample_alias_file.txt` -- alias file with various entry types
  for round-trip testing

### Temporary directories

Integration tests create temporary directories for each test
(using `tempfile` crate or similar), set `--base-path` to point
there, and clean up afterward. Tests must not share state.


### Daemon process harness

The two-instance integration tests run real daemon processes (the
actual binary, not in-process threads). This is essential: real
processes mean real PID files, real signal handling, real process
isolation, and real mTLS connections over localhost TCP.

A test harness module manages the daemon lifecycle:

**Startup:**
```rust
struct TestDaemon {
    child: Child,
    base_path: PathBuf,
    listen_port: u16,
}

impl TestDaemon {
    fn start(base_path: &Path) -> Result<Self> {
        // spawn: env!("CARGO_PKG_NAME") --base-path {path} daemon
        // wait for readiness
        // return handle
    }
}
```

**Readiness detection:** After spawning the daemon process, the
harness must wait until it is actually ready to accept
connections before running test actions. Approach: poll the
listen port with a TCP connect attempt, with a timeout (e.g.,
5 seconds). The daemon is ready when the port accepts a
connection. This avoids adding test-only code to the production
binary.

**Cleanup on failure:** The harness implements `Drop` to send
SIGTERM and wait for the process to exit. This ensures daemons
are cleaned up even if a test panics mid-way. The `Drop`
implementation is the safety net; tests should also explicitly
stop daemons to verify clean shutdown.

```rust
impl Drop for TestDaemon {
    fn drop(&mut self) {
        // SIGTERM, then wait with timeout, then SIGKILL
    }
}
```

**Running test actions:** Once both daemons are ready, the
harness runs pipe or CLI subcommands against them by spawning
short-lived processes with the appropriate `--base-path`. These
are normal `Command::new(env!("CARGO_PKG_NAME"))` calls that complete
and return an exit code.

**Timing-sensitive tests:** Some scenarios (simultaneous
initiation, inbound during outbound) require things to happen
concurrently. With real processes, precise timing is not
possible. Two approaches:

- **Accept non-determinism.** Run the test multiple times; it
  should always produce a valid outcome (one succeeds, one gets
  Busy), even if which side "wins" varies. The assertion is on
  the invariant (both aliases exist after retries, files are
  consistent), not on which specific side succeeds first.

- **Use the unit-level tests for determinism.** The sync
  protocol's in-memory transport allows precise control of
  message ordering. Test the exact collision scenarios there.
  The two-instance integration test only needs to verify that
  the real system handles collisions gracefully, not that it
  handles them in a specific order.


### Two layers of transaction testing

This is worth stating explicitly:

| Layer                | Transport    | Speed  | Deterministic | Tests what                         |
|----------------------|-------------|--------|---------------|------------------------------------|
| Unit (sync protocol) | In-memory   | Fast   | Yes           | Protocol logic, lock behavior,     |
|                      |             |        |               | state transitions, crash recovery  |
| Integration (two     | Real mTLS   | Slower | Mostly        | Real binary, real TLS, real        |
| instance)            | over TCP    |        |               | processes, real PID files           |

Both layers are necessary. The unit tests catch protocol bugs
quickly and deterministically. The integration tests catch
problems that only appear with real processes, real network
connections, and real filesystem interactions.


## What We Cannot Test Before Production

- Real Postfix routing (does `makeaddress@domain` reach our pipe
  transport?)
- Real Postfix alias resolution (does the .db file work?)
- Real `adduser` on the target Debian version
- Real `systemctl` enable/start
- Network latency and reliability between servers 3,000 miles
  apart
- arm64 execution (cross-compiled binary)

The first four are configuration verification, tested once during
the first real install. The `status` subcommand verifies peer
connectivity and alias consistency for ongoing checks. The arm64
binary is structurally identical to the amd64 build and does not
use architecture-specific code.
