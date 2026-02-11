# sync-protocol Crate Implementation Plan

## Context

Phase 1, step 2 of implementation-order.md. The sync-protocol
crate is a simplified two-phase commit with crash recovery for
synchronizing data between exactly two peers. Completely generic --
no knowledge of aliases, email, or files. Currently stub only.

This is the hardest distributed systems logic in the project.
Thorough isolated testing prevents the worst class of bugs.


## Dependencies to Add

**Workspace Cargo.toml** -- add to `[workspace.dependencies]`:
- `serde_json = "1"`
- `uuid = { version = "1", features = ["v4"] }`

**crates/sync-protocol/Cargo.toml**:
- `thiserror`, `serde`, `serde_json`, `uuid` (all workspace)
- dev-dependency: `sha2` (workspace) for mock fingerprinting


## Module Structure (7 new files + rewrite lib.rs)

```
crates/sync-protocol/src/
  lib.rs           SyncEngine struct, constructors, re-exports, test_support mocks
  error.rs         SyncError enum, BoxError type alias
  types.rs         SyncRequest, SyncResponse, SyncOutcome, TransactionRecord,
                   TransactionState, RecoveryAction
  traits.rs        Transport, SyncStorage, TransactionStore, SyncLock, LockGuard
  codec.rs         JSON encode/decode of SyncRequest and SyncResponse
  responder.rs     SyncEngine::handle_request(), handle_raw_request()
  initiator.rs     SyncEngine::initiate()
  recovery.rs      SyncEngine::recover()
```


## Key Design Decisions

**SyncEngine is generic**: `SyncEngine<S: SyncStorage, J: TransactionStore, L: SyncLock>`.
Avoids boxing, allows monomorphization for both production and test types.
Transport is NOT owned -- passed as `&dyn Transport` to initiate() and recover().

**Four traits** (all in traits.rs, all implemented by other crates):
- `Transport` -- exchange(&[u8]) -> Result<Vec<u8>>. Raw bytes. Communications crate implements.
- `SyncStorage` -- read/fingerprint/write. Binary crate wraps alias-file to implement.
- `TransactionStore` -- persist_staged/mark_sent/load/delete/list_stale. Binary crate implements (file-based).
- `SyncLock` -- try_acquire() -> Option<Guard>. Binary crate implements (flock). Guard released on drop.

**Wire serialization**: serde_json, handled by codec.rs. Transport carries raw bytes.
The sync-protocol crate owns the serialization format decision.

**Error handling**: thiserror (library crate). `BoxError = Box<dyn Error + Send + Sync>`
for trait method returns. No anyhow.

**Return types**: `initiate()` returns `Result<SyncOutcome, SyncError>`.
`SyncOutcome` has only two variants: `Committed` and `AlreadyDone`.
All non-success cases (PeerBusy, Mismatch, transport errors, etc.) are `SyncError` variants.


## Implementation Order (within the crate)

Build bottom-up, testing each module before moving on:

1. **error.rs** -- no internal deps
2. **types.rs** -- depends on serde only, derives Serialize/Deserialize
3. **traits.rs** -- depends on error.rs, types.rs
4. **codec.rs** -- depends on error.rs, types.rs
5. **lib.rs** -- SyncEngine struct + module decls + re-exports + test_support mocks
6. **responder.rs** -- simplest protocol logic, tests use mocks from step 5
7. **initiator.rs** -- most complex, 13-step flow with error cleanup rules
8. **recovery.rs** -- shares send_request helper with initiator


## Protocol Logic Summary

**Responder** (handle_request):
- Try lock -> Busy if held
- Read current data, compute fingerprints
- CRITICAL ORDER: check AlreadyDone BEFORE Mismatch
- If current_fp == new_fp -> AlreadyDone
- If current_fp == expected_fp -> write, Committed
- Else -> Mismatch

**Initiator** (initiate):
1. Acquire lock (fail: LockBusy)
2. Run crash recovery on stale transactions
3. Read current data
4. Call prepare callback (app-specific, under lock)
5. Compute expected_fingerprint
6. Persist transaction as Staged
7. Mark transaction as Sent (BEFORE network)
8. Send request via transport
9. On Committed/AlreadyDone: write locally, delete transaction
10. On Busy/Mismatch/Error: delete transaction, return error
11. Release lock (guard drop)

Error cleanup rules (from spec):
- Before transaction file exists: just release lock
- Staged not yet sent: delete transaction file
- After marked sent: LEAVE file for crash recovery

**Recovery** (recover):
- Stale staged: delete (never reached peer)
- Stale sent: resend (responder is idempotent), commit locally on success


## Test Strategy (~35 tests)

All tests use in-memory mocks defined in lib.rs `test_support` module.
Mock implementations: MockStorage (RefCell<Vec<u8>>), MockTransport
(configurable response), MockTransactionStore (HashMap), MockLock (atomic flag).

Tests validate SPECIFIC outcomes -- not just is_ok(). Check variant,
verify mock storage contents, verify transaction store state.

**By module**:
- error.rs: 3 tests (Display, std::error::Error, BoxError construction)
- types.rs: 4 tests (serde round-trips for all Serialize types)
- codec.rs: 4 tests (round-trips, invalid input)
- responder.rs: 7 tests (Committed, AlreadyDone, Mismatch, Busy, storage errors, critical check-order)
- initiator.rs: 9 tests (all outcomes, lock busy, prepare fails, transport error cleanup, local commit failure)
- recovery.rs: 5 tests (no stale, staged deletion, sent resend variants)
- lib.rs integration: 3 tests (loopback round-trip, crash recovery round-trip)


## Verification

```bash
just fmt       # format
just lint      # zero clippy warnings with --all-targets
just test      # ~130+ workspace tests (97 existing + ~35 new)
```

After: update implementation-order.md step 2 as DONE.
