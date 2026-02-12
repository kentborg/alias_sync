# End-to-End Integration Tests Plan

## Context

Phase 3 is functionally complete (240 tests, lint clean), but tests are mostly unit-level. The user's goal is "correct the first time I run it." Without automated end-to-end tests that exercise the real binary against mock filesystems, confidence depends on manual testing. This plan adds ~8 integration tests that exercise every subcommand through the real binary, with two cooperating processes for sync tests.

## Approach

Extend `tests/binary_integration.rs` (currently 163 lines, 2 tests) with shared helpers and ~8 new tests. All tests use temp directories for full isolation and run in parallel.

## Shared Test Helpers

Add these to `tests/binary_integration.rs` before the test functions:

### `fn mock_commands_bin() -> &'static str`
Returns `env!("CARGO_BIN_EXE_mock_commands")` path.

### `fn maintainer_scripts_bin() -> &'static str`
Returns `env!("CARGO_BIN_EXE_maintainer_scripts")` path.

### `fn find_free_port() -> u16`
Bind `TcpListener` to `127.0.0.1:0`, read `local_addr().port()`, drop listener, return port. Small race window is acceptable for tests.

### `fn create_mock_symlinks(base: &Path)`
Create `usr/sbin/` and `usr/bin/` directories, then symlink each mock command name (sendmail, postalias, postmap, postconf, postfix, adduser, deluser, delgroup, systemctl, getent, chown, chmod) to `mock_commands_bin()`. Also creates `var/log/` for mock command logging.

### `fn generate_cert_pair() -> (String, String, String, String)`
Generate two EC P-256 certs with rcgen. Returns `(key_a_pem, cert_a_pem, key_b_pem, cert_b_pem)`. Each cert trusts the other (A's peer.crt = B's server.crt and vice versa).

### `fn setup_server_filesystem(base: &Path, port: u16, peer_port: u16, key_pem: &str, cert_pem: &str, peer_cert_pem: &str)`
Creates complete mock filesystem in a tempdir:
- Directories: `etc/alias_sync`, `var/lib/alias_sync`, `var/run`, `etc/postfix`, `etc` (passwd)
- Config: `etc/alias_sync/config.toml` with listen_port and peer_address
- Certs: `server.key`, `server.crt`, `peer.crt`
- Empty alias file: `var/lib/alias_sync/auto_aliases`
- Mock symlinks via `create_mock_symlinks()`
- Empty `etc/passwd` for mock user commands

### `fn start_daemon(base: &Path) -> Child`
Spawns `alias_sync --base-path {base} daemon`, waits for PID file to appear (polling, 5s timeout), then 200ms extra for listener readiness. Returns the Child handle.

### `fn stop_daemon(child: &mut Child)`
Sends SIGTERM, waits with 10s timeout (reuse existing `wait_with_timeout`).

### `fn read_mock_log(base: &Path) -> String`
Reads `{base}/var/log/mock_commands.log`, returns contents (or empty string if missing).

### `struct TwoServerFixture`
Bundles two tempdirs + ports + cert pair. Constructor calls `find_free_port()` twice, `generate_cert_pair()`, `setup_server_filesystem()` for each side. Fields: `dir_a`, `dir_b`, `base_a` (Path), `base_b` (Path), `port_a`, `port_b`.

## Tests (8 new tests, bringing total from 240 to 248)

### Test 1: `setup_subcommand_creates_filesystem`
**What:** Run `alias_sync setup` against a bare tempdir with CLI args.
**Setup:** Tempdir with only `create_mock_symlinks()` (no config/certs).
**Run:** `alias_sync --base-path {base} setup --listen-port 9001 --peer-address peer:9002` with `stdin(Stdio::null())`.
**Assert:**
- Exit 0
- `etc/alias_sync/config.toml` exists, contains `listen_port = 9001` and `peer_address = "peer:9002"`
- `etc/alias_sync/server.key` and `server.crt` exist
- `var/lib/alias_sync/auto_aliases` exists
- `var/lib/alias_sync/auto_aliases.db` exists (postalias ran)
**Idempotency:** Run setup again with same args, verify exit 0, files unchanged (compare content/size).

### Test 2: `setup_idempotency_preserves_existing_certs`
Could be combined with Test 1. Run setup twice, verify server.key content is identical (wasn't regenerated).

*Decision: combine into Test 1 as a second phase.*

### Test 3: `status_with_running_daemon`
**What:** Start daemon A, run status from B pointing at A.
**Setup:** `TwoServerFixture::new()`.
**Run:**
1. `start_daemon(&base_a)`
2. `alias_sync --base-path {base_b} status` — capture stdout
**Assert:**
- Exit 0
- Stdout contains "peer" and some indication of healthy connection
- Stdout mentions matching fingerprints (both empty)
**Cleanup:** `stop_daemon()`

### Test 4: `new_alias_full_sync`
**What:** Start daemon A, run new-alias from B, verify alias on both sides.
**Setup:** `TwoServerFixture::new()`.
**Run:**
1. `start_daemon(&base_a)`
2. `alias_sync --base-path {base_b} new-alias testalias user@example.com A test alias`
**Assert:**
- Exit 0
- `base_b/var/lib/alias_sync/auto_aliases` contains "testalias"
- `base_a/var/lib/alias_sync/auto_aliases` contains "testalias"
- `base_b/var/lib/alias_sync/auto_aliases.db` mtime updated (postalias ran on B)
- `base_a/var/lib/alias_sync/auto_aliases.db` mtime updated (postalias ran on A... actually A uses `AliasStorage::write()` which calls postalias in the daemon's handler — but the daemon calls real postalias via mock. Yes, .db should update on A too.)
- Mock log on B shows postalias invocation
**Cleanup:** `stop_daemon()`

### Test 5: `new_alias_conflict_detection`
**What:** Create an alias, then try to create the same alias again.
**Setup:** `TwoServerFixture::new()`.
**Run:**
1. `start_daemon(&base_a)`
2. First: `new-alias testalias user@example.com desc` — should succeed (exit 0)
3. Second: `new-alias testalias other@example.com desc` — should fail
**Assert:**
- First exits 0, alias file contains "testalias"
- Second exits non-zero (conflict detected in Stage 2 prepare callback under lock)
- Alias file still has original destination (not overwritten)
**Cleanup:** `stop_daemon()`

*Note: new-alias errors propagate via `?` in main.rs → anyhow error → exit 1. The conflict is detected inside the prepare_add closure, which returns an error that SyncEngine propagates.*

### Test 6: `pipe_subcommand_full_email_sync`
**What:** Pipe an e-mail to B, verify alias created on both sides, confirmation sent.
**Setup:** `TwoServerFixture::new()`.
**Compose email:** RFC 5322 message with Subject: `newalias` and body: `A test description`
**Run:**
1. `start_daemon(&base_a)`
2. `alias_sync --base-path {base_b} pipe --sasl-user user@example.com --sender user@example.com --recipient alias-create@example.com` with email on stdin
**Assert:**
- Exit 0
- `base_b/var/lib/alias_sync/auto_aliases` contains "newalias"
- `base_a/var/lib/alias_sync/auto_aliases` contains "newalias"
- `base_b/var/lib/alias_sync/mock_mail/` contains at least one .eml file (confirmation email)
- The .eml file content mentions "newalias" (confirmation references the created alias)
**Cleanup:** `stop_daemon()`

### Test 7: `pipe_unauthenticated_silent_drop`
**What:** Pipe with empty SASL user — should silently drop (exit 0, no alias created).
**Setup:** Single tempdir with `setup_server_filesystem()` (no daemon needed — auth check happens before sync attempt).
**Run:** `alias_sync --base-path {base} pipe --sasl-user "" --sender user@example.com --recipient alias-create@example.com` with `Stdio::null()` on stdin (empty input, immediate EOF — the email read succeeds with empty bytes, then auth check fires before parsing).
**Assert:**
- Exit 0 (silent drop, not an error)
- Alias file unchanged (no alias added)
- No mail in mock_mail/ (no error email sent)

*CLI note: `--sasl-user` is a required String arg in clap. Empty string `""` triggers `AuthError::Unauthenticated` in `email_auth::validate_pipe_auth()`. The pipe handler returns `PipeOutcome::SilentDrop` (exit 0) before attempting any sync.*

### Test 8: `maintainer_scripts_postinst_and_postrm`
**What:** Run maintainer_scripts as postinst/postrm against mock filesystem.
**Setup:** Tempdir with mock symlinks + empty `etc/passwd`. Also symlink `alias_sync` binary into `usr/sbin/alias_sync` (postinst calls it for setup).
**Run:**
1. Create symlinks: `postinst` -> maintainer_scripts binary, `postrm` -> same
2. Run `postinst configure` with env: `DPKG_ROOT={base}`, `LISTEN_PORT=9001`, `PEER_ADDRESS=peer:9002`, `stdin(Stdio::null())`
3. Run `postrm purge` with env: `DPKG_ROOT={base}`
**Assert (postinst):**
- Exit 0
- `etc/alias_sync/config.toml` exists
- `etc/alias_sync/server.key` exists
- Mock log contains adduser/getent (user creation), chown/chmod (ownership), systemctl (service enable/start)
**Assert (postrm purge):**
- Exit 0
- `etc/alias_sync/config.toml` gone
- `etc/alias_sync/server.key` gone
- `var/lib/alias_sync/auto_aliases` gone
- Mock log contains deluser (user removal)

## What About Recovery Test?

The daemon recovery thread has a 20-second initial delay (`INITIAL_RETRY_INTERVAL`). A test would need to wait ~25 seconds and requires correct wire-format transaction files with matching fingerprints. The unit tests in `application.rs` already cover `list_stale()`, PID liveness, and recovery logic. The integration value (confirming the thread spawns and timer fires) doesn't justify the 25-second wait in CI. **Skip this as an integration test** — the unit tests provide sufficient coverage.

## What About mock_commands setup Test?

The `mock_commands setup` subcommand creates filesystem trees at *fixed paths* (`./data/debug_filesystems/server-a/b`), not in tempdirs. Running it in tests would:
- Create files outside the tempdir (not isolated)
- Conflict with parallel tests or manual dev use
- Require cleanup

**Skip this** — the setup logic is simple (mkdir + symlink), and every other test exercises mock command symlinks via `create_mock_symlinks()`. The Justfile `setup-mocks` recipe covers manual verification.

## Files Modified

- `tests/binary_integration.rs` — extend from ~163 lines to ~800-1000 lines

No other files need changes.

## Verification

After implementation:
1. `just test` — all 248 tests pass
2. `just lint` — clean
3. `just test-pattern "binary_integration"` — specifically run the new tests
4. Review mock_commands.log output from test runs to confirm expected commands were invoked
