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
3. **Installation tests** -- exercise the `.deb` postinst and
   the setup subcommand, catch installation sequencing errors.

The mock commands system (see mock-commands.md) makes layers 2
and 3 possible on a development machine without Postfix or
system services.


## Unit Tests

### Alias file round-tripping

Parse an alias file, write it back, parse the result. The two
parses must produce identical in-memory structures. This is the
single most important property to test because the alias file is
the persistent shared state between the two servers.

Cases:
- Empty file
- File with only standard aliases (metadata entries)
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
- Valid SASL user, matching sender -> accept
- Empty SASL user (unauthenticated) -> silent drop (exit 0)
- SASL user doesn't match sender -> reject
- SASL method present but user empty -> silent drop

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

### Sync protocol state machine

The sync protocol has well-defined states and transitions. Test
each transition, including error paths:
- Normal flow: propose -> accept -> commit -> done
- Proposal rejected (conflict detected by peer)
- Peer unreachable during proposal
- Peer unreachable during commit (requires recovery)
- Duplicate proposal (transaction ID collision)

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

**Concurrent pipe invocations:**
1. Start two pipe subcommand processes simultaneously on
   server-a.
2. One should succeed, the other should get a pidlock
   contention error (temporary failure, Postfix retries later).

**Alias file divergence:**
1. Manually edit one server's alias file to create a mismatch.
2. Attempt alias creation.
3. Verify exit code 69 (EX_UNAVAILABLE) indicating divergence.


## Installation Tests

These run `dpkg --root=...` with the built `.deb` package.
Requires mock command symlinks in the debug tree (see
mock-commands.md).

### First install

1. Build the `.deb` with `cargo deb`.
2. Install into both debug roots with `dpkg --root=...`.
3. Verify `mock_commands.log` contains, in order:
   - `adduser --system --group ...`
   - `chown` and `chmod` calls for each expected file
   - `postconf -h` queries for Postfix guidance
   - `postmap` for transport file
   - `postfix reload`
   - `systemctl daemon-reload`
   - `systemctl enable alias_sync`
   - `systemctl start alias_sync`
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
3. Verify `deluser --system alias_sync` was called.
4. Verify Postfix cleanup guidance was printed.


## Test Infrastructure

### mock_commands.log parsing

A shared module (usable by both the test suite and the mock
binary itself) that parses `mock_commands.log` into a structured
list of `(command, arguments)` entries. Tests use this to assert
on the sequence and content of external command calls.

### Mock mail spool

The mock `sendmail` writes captured e-mails to files under
`{base_path}/var/lib/alias_sync/mock_mail/`. Tests read these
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
