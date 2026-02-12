# Plan: Phase 3 Step 5 — application.rs

## Context

All three library crates (sync-protocol, alias-file, communications) and all four
Phase 3 leaf modules (postfix, email_auth, email_format, cert_watch) are complete.
application.rs is currently a one-line stub. This is the capstone module that wires
everything together: trait implementations for the sync protocol, subcommand handlers
(pipe, new-alias, daemon, status), and the daemon's multi-thread architecture.

The goal: after this step, every subcommand is functional and tested against the
mock_commands debug filesystem. The two-instance integration test (two daemons on
localhost with real mTLS) is the capstone.


## New Dependencies

Add to root `Cargo.toml` `[dependencies]`:
- `signal-hook = "0.3"` — register SIGTERM/SIGINT handlers, sets AtomicBool on signal
- `libc = "0.2"` — `kill(pid, 0)` for stale PID detection in FileTransactionStore

No need for direct `sha2` (alias_file::fingerprint wraps it) or `uuid`
(sync-protocol generates transaction IDs; FileTransactionStore just uses `record.id`).


## Module Structure

Keep as a single flat file `src/modules/application.rs` per code-layout.md convention.
Expected ~1200-1500 lines including tests. If it grows unwieldy during implementation
we can split into `application/mod.rs` + sub-modules (transparent to `pub mod application`
in mod.rs). The existing largest module is postfix.rs at 551 lines, so this will be
notably larger — but it IS the integrating module.


## Concrete Types to Implement

### 1. AliasStorage — implements `SyncStorage`

```
Data = String           (normalized alias file content)
Fingerprint = String    (SHA-256 hex)
```

Fields: `alias_file_path: PathBuf`

- `read()`: `fs::read_to_string`, `alias_file::parse`, `alias_file.serialize()`
  (parse+serialize = normalize). Return the serialized string.
- `fingerprint(data)`: `alias_file::fingerprint(data.as_bytes())`
- `write(data)`: Atomic write (write to `.tmp.{pid}` in same dir, rename into place),
  then `postfix::run_postalias(&alias_file_path)`. On postalias failure: restore
  previous file, return error.

### 2. FileTransactionStore — implements `TransactionStore<String, String>`

Fields: `dir: PathBuf` (the var_lib_dir)

File naming: `staged.{pid}_{txn_id}` / `sent.{pid}_{txn_id}`

- `persist_staged(record)`: Serialize record to JSON, write to `staged.{pid}_{id}`
- `mark_sent(id)`: Rename `staged.*_{id}` → `sent.*_{id}` (find by scanning for `id`)
- `load(id)`: Find file matching `*_{id}`, read + deserialize
- `delete(id)`: Find file matching `*_{id}`, remove
- `list_stale()`: Scan dir for `sent.*` files, parse PID from filename, check if PID
  is alive via `libc::kill(pid, 0)`. Return IDs of files whose PID is dead.

### 3. FileSyncLock — implements `SyncLock`

Fields: `lock_path: PathBuf`

Uses `std::fs::File::try_lock()` (stable since Rust 1.75). Guard holds the File
handle; dropping it releases the lock.

```rust
struct FileLockGuard { _file: File }
```

### 4. Wire Format — Application Message Envelope

The sync-protocol's SyncRequest/SyncResponse don't include a `type` field for
dispatch. The application layer adds a typed envelope so the listener can distinguish
sync_request from status_request.

**Wire types** — a single tagged enum for all messages:

```rust
#[derive(Serialize, Deserialize)]
#[serde(tag = "type")]
enum WireMessage {
    #[serde(rename = "sync_request")]
    SyncRequest { expected_fingerprint: String, new_content: String },
    #[serde(rename = "sync_response")]
    SyncResponse { result: SyncResult },
    #[serde(rename = "status_request")]
    StatusRequest,
    #[serde(rename = "status_response")]
    StatusResponse { fingerprint: String, alias_count: usize },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "result")]
enum SyncResult {
    #[serde(rename = "committed")]  Committed,
    #[serde(rename = "already_done")] AlreadyDone,
    #[serde(rename = "busy")]       Busy,
    #[serde(rename = "mismatch")]   Mismatch,
    #[serde(rename = "error")]      Error { message: String },
}
```

Conversion functions between `sync_protocol::SyncRequest<String,String>` /
`SyncResponse` and their WireMessage equivalents (field-by-field copy + match).

**AppTransport** — a thin wrapper implementing `sync_protocol::Transport`:
- Holds a reference to PeerTransport
- `exchange(bare_request_bytes)`:
  1. Decode as `sync_protocol::SyncRequest<String, String>`
  2. Convert to `WireMessage::SyncRequest`
  3. Serialize to JSON, send via inner PeerTransport
  4. Receive JSON response, deserialize as WireMessage
  5. Convert `WireMessage::SyncResponse` → `sync_protocol::SyncResponse`
  6. Re-encode as bare sync_protocol response bytes
  7. Return

This lets SyncEngine work unchanged — it calls transport.exchange() with its
own codec format, and AppTransport transparently bridges to the application wire
format.

**Listener handler** — the `Fn(&[u8]) -> Vec<u8>` closure:
1. Deserialize incoming bytes as `WireMessage`
2. Match on variant:
   - `SyncRequest` → convert to `sync_protocol::SyncRequest`, call
     `engine.handle_request()`, convert result to `WireMessage::SyncResponse`
   - `StatusRequest` → read alias file, compute fingerprint, count entries,
     build `WireMessage::StatusResponse`
3. Serialize response WireMessage, return bytes

**Status subcommand** — bypasses SyncEngine entirely:
- Builds PeerTransport directly
- Serializes `WireMessage::StatusRequest` to JSON, calls `transport.exchange()`
  (via the raw Transport trait — same bytes-in/bytes-out interface)
- Deserializes response as `WireMessage::StatusResponse`
- No AppTransport wrapper needed (status doesn't use SyncEngine)


## Implementation Sub-Steps

Each step ends with `just lint && just test` passing. Steps build incrementally.

### Step 1: Infrastructure Types + Wire Format (~400 lines + tests)

**Build**: AliasStorage, FileTransactionStore, FileSyncLock, WireMessage types,
AppTransport wrapper, conversion functions.

**Add deps**: signal-hook, libc to Cargo.toml.

**Tests** (using mock_commands debug filesystem where needed):
- AliasStorage: read/write/fingerprint round-trip, atomic write resilience,
  postalias integration, write-rollback on postalias failure
- FileTransactionStore: full lifecycle (persist→mark_sent→load→delete),
  list_stale with dead/alive PIDs, missing file handling
- FileSyncLock: acquire/release, second acquire returns None, guard drop releases
- WireMessage: serialize/deserialize round-trips for all 4 variants
- AppTransport: mock PeerTransport, verify envelope wrapping/unwrapping

**Checkpoint**: `just lint && just test` — 215 existing + ~20 new tests pass.

### Step 2: Subcommand Handlers + main.rs Wiring (~600 lines + tests)

**handle_new_alias(config, alias, destination, description) -> Result<()>**
1. `alias_file::validate_alias_name(&alias)` — reject bad names early
2. Stage 1: `postfix::alias_exists_in_external_maps(&alias, &alias_file, &base_path)`
3. Build AliasStorage, FileTransactionStore, FileSyncLock → SyncEngine
4. Build PeerTransport → AppTransport
5. Retry loop (SYNC_CONNECT_ATTEMPTS=3, SYNC_RETRY_DELAY=2s):
   - `engine.initiate(&transport, |current| { prepare_add(current, &alias, &dest, &desc) })`
   - prepare_add: parse alias file, check contains_alias (Stage 2 conflict),
     build AliasEntry with today's date, add_entry, serialize, return
6. Success: print confirmation to stdout
7. Failure: anyhow error → caller prints to stderr, exit 1

**handle_pipe(config, sasl_user, sender, recipient) -> Result<PipeOutcome>**

Returns a `PipeOutcome` enum (or custom error) so main.rs can map to exit codes:
- `PipeOutcome::Success` → exit 0
- `PipeOutcome::SilentDrop` → exit 0 (unauthenticated, logged)
- `PipeOutcome::ErrorEmailed` → exit 0 (peer unreachable, error email sent)
- Errors carry an exit code: EX_DATAERR(65), EX_NOPERM(77), EX_UNAVAILABLE(69),
  EX_TEMPFAIL(75), EX_SOFTWARE(70)

Flow:
1. Read stdin to Vec<u8>
2. validate_pipe_auth → Unauthenticated yields SilentDrop; Mismatch → EX_NOPERM
3. parse_alias_request → EmailError → EX_DATAERR
4. validate_alias_name → AliasNameError → EX_DATAERR
5. destination = sasl_user (pipe restricts to self-delivery)
6. domain = recipient.split('@').last()
7. Stage 1 conflict → EX_DATAERR
8. Sync with retries (same engine setup as new-alias)
9. Success: compose_confirmation → send_mail → PipeOutcome::Success
10. Transport error (peer unreachable): compose_error → send_mail → ErrorEmailed
11. Mismatch → EX_UNAVAILABLE
12. Other sync error → EX_SOFTWARE

**handle_status(config) -> Result<bool>** (returns false if any check fails)
1. Config: print ok + path
2. Certificates: check server.key, server.crt exist; peer.crt exists or "degraded"
3. Alias file: read, count, fingerprint (truncated to 8 hex chars for display)
4. Peer: build PeerTransport, serialize WireMessage::StatusRequest, exchange(),
   deserialize StatusResponse, measure RTT with Instant::now()
5. Consistency: compare local fingerprint vs peer's

**handle_daemon(config) -> Result<()>**
1. Write PID file (config.server_pid_file())
2. Load cert material → TlsState → Arc<RwLock<TlsState>>
3. Build AliasStorage, FileTransactionStore, FileSyncLock → SyncEngine → Arc
4. Create shutdown: Arc<AtomicBool>
5. signal_hook::flag::register(SIGTERM, &shutdown)
6. signal_hook::flag::register(SIGINT, &shutdown)
7. Spawn listener_thread (see Step 3)
8. Spawn recovery_thread (see Step 3)
9. Spawn cert_watch_thread: CertWatcher::new + run(&shutdown)
10. Park main thread: loop { sleep(1s); if shutdown.load() { break } }
11. Join all threads (with timeout logging)
12. Remove PID file
13. Log clean shutdown

**Wire main.rs**: Replace stubs. Pipe returns PipeOutcome → main.rs maps to
process::exit(). Other subcommands return Result → main.rs prints error, exit 1.

**Tests**:
- handle_new_alias: create alias in mock filesystem, verify file contents
- handle_pipe: mock email on stdin, verify confirmation email in mock_mail/
- handle_status: verify output format (mock peer for now — can defer peer
  connectivity test to Step 3)
- handle_pipe error paths: unauthenticated, bad format, conflict

**Checkpoint**: `just lint && just test` — all pass.

### Step 3: Daemon Threads + Integration Tests (~400 lines + tests)

**Listener thread**:
- `PeerListener::bind("0.0.0.0:{port}", tls_state)`
- `listener.run(handler, &shutdown)`
- Handler closure captures Arc<SyncEngine> + alias_file_path:
  - Deserialize WireMessage from bytes
  - SyncRequest → convert to sync_protocol::SyncRequest, engine.handle_request(),
    convert SyncResponse → WireMessage, serialize
  - StatusRequest → read+fingerprint+count, build StatusResponse, serialize
  - Deserialization failure → WireMessage::SyncResponse with Error result
- Thread wrapped in `catch_unwind` (spec: "a panic cannot bring down the daemon")

**Recovery thread**:
- Loop until shutdown:
  - Sleep for retry_interval (in 1-second chunks for responsiveness)
  - list_stale() — if empty, continue
  - Build PeerTransport → AppTransport
  - engine.recover(&app_transport)
  - Success: log, reset interval to INITIAL_RETRY_INTERVAL
  - Transport error: log, double interval (capped at MAX_RETRY_INTERVAL)
  - Other error (Mismatch): log as critical, reset interval (don't spin)
- Wrapped in `catch_unwind`

**Cert-watch thread**: Trivial — `CertWatcher::new(base_path, tls_state).run(&shutdown)`

**Integration tests**:
- Daemon lifecycle: start daemon, verify PID file, send SIGTERM, verify clean shutdown
- **Two-instance test** (the capstone):
  1. Set up two mock filesystems (server-a on port 18001, server-b on port 18002)
  2. Run setup for both (creates config, certs, alias files)
  3. Generate test certs with rcgen, exchange peer certs
  4. Start both daemons in background threads
  5. Call handle_new_alias on instance A
  6. Wait briefly, read alias file on instance B
  7. Verify alias appears on both sides with matching fingerprints
  8. Send shutdown to both, join threads

**Checkpoint**: `just lint && just test` — full green. Manual smoke test with
mock_commands filesystem.


## Exit Code Handling

Define constants for sysexits codes used by pipe:
```rust
const EX_DATAERR: i32 = 65;
const EX_UNAVAILABLE: i32 = 69;
const EX_SOFTWARE: i32 = 70;
const EX_TEMPFAIL: i32 = 75;
const EX_NOPERM: i32 = 77;
```

main.rs catches errors from handle_pipe and maps to `std::process::exit()` with
the appropriate code. Or handle_pipe returns a custom error type that carries
the exit code.


## Key Files Modified

- `src/modules/application.rs` — the main implementation (~1200-1500 lines)
- `src/main.rs` — replace stubs with calls to application handlers
- `src/modules/constants.rs` — remove `#[allow(dead_code)]` from constants now consumed
  (CONNECT_TIMEOUT, REQUEST_TIMEOUT, INITIAL_RETRY_INTERVAL, MAX_RETRY_INTERVAL,
  SYNC_CONNECT_ATTEMPTS, SYNC_RETRY_DELAY, ADMIN_ADDRESS, SERVER_PID_PATH,
  SYNC_LOCK_PATH)
- `Cargo.toml` — add signal-hook, libc


## Key Existing Functions to Reuse

- `alias_file::parse()`, `AliasFile::serialize()`, `alias_file::fingerprint()`,
  `alias_file::validate_alias_name()`, `AliasFile::contains_alias()`,
  `AliasFile::add_entry()`, `AliasFile::alias_count()`
- `postfix::run_postalias()`, `postfix::send_mail()`,
  `postfix::alias_exists_in_external_maps()`
- `email_auth::validate_pipe_auth()`
- `email_format::parse_alias_request()`, `compose_confirmation()`, `compose_error()`
- `cert_watch::CertWatcher::new()`, `CertWatcher::run()`
- `communications::CertMaterial::from_pem()`, `TlsState::from_material()`,
  `PeerTransport::new()`, `PeerListener::bind()`, `PeerListener::run()`
- `sync_protocol::SyncEngine::new()`, `initiate()`, `handle_request()`,
  `handle_raw_request()`, `recover()`
- `runtime_config::Config` path resolution methods
- `runtime_config::resolve_path()` (module-level function)


## Verification

1. `just lint` — clippy clean with --all-targets
2. `just test` — all existing 215 tests still pass + new tests
3. Manual smoke test with mock_commands:
   - `cargo run -- --base-path ./data/debug_filesystems/server-a setup`
   - `cargo run -- --base-path ./data/debug_filesystems/server-a new-alias test-alias kent "Test alias"`
   - `cargo run -- --base-path ./data/debug_filesystems/server-a status`
4. Two-instance test runs as part of `just test`


## Resolved Design Decisions

1. **Thread panics**: Yes, `catch_unwind` for listener and recovery threads. Spec says
   "a panic cannot bring down the daemon." Cert-watch too for consistency.

2. **Status transport**: Bypasses SyncEngine entirely. Uses PeerTransport directly
   with WireMessage::StatusRequest/StatusResponse. No AppTransport wrapper needed.

3. **Listener handler**: `Fn(&[u8]) -> Vec<u8>` — receives full WireMessage JSON,
   dispatches by variant, returns WireMessage JSON. Errors become SyncResponse::Error.

4. **File locking**: `std::fs::File::try_lock()` (stable since Rust 1.75). No external
   crate needed. Guard holds File; drop releases lock.

5. **PID liveness**: `libc::kill(pid, 0)` for FileTransactionStore::list_stale().
   ESRCH means dead. EPERM means alive (different user). Zero means alive.

6. **Atomic write**: Write to temp file (`{path}.tmp.{pid}`), rename into place.
   On postalias failure, rename original back (best-effort rollback).

7. **Pipe error handling**: handle_pipe returns PipeOutcome enum, not Result.
   main.rs maps variants to exit codes. Peer-unreachable sends error email and
   returns PipeOutcome::ErrorEmailed (exit 0).
