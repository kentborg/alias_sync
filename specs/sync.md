# Sync Protocol

## Purpose

Essentially a compare-and-swap between two peers, with crash recovery
via transaction journaling.

Synchronize a blob of data between exactly two peers so both maintain
identical content. When one peer modifies its data, the change
propagates to the other.

This is a two-way protocol between two symmetric peers. Either can
initiate as the client, with the other responding as the server.

The protocol is indifferent to what the data represents. It needs only
to be sendable as a blob and fingerprintable as with a hash.


## Transport Requirements

This protocol requires a transport that provides:

1. **Request-response exchange**: send one message, receive one reply
2. **Peer authentication**: each side knows it is talking to the
   correct peer
3. **Inbound handler**: accept connections from the peer and call a
   registered handler with each request
4. **Distinct error conditions**: peer unreachable vs. other failures

The reference transport is described in `communications.md`, but any
implementation meeting these requirements is suitable (including
in-memory channels for testing).


## Exclusive Lock

The sync protocol maintains an exclusive lock to prevent concurrent
access to the data. At most one transaction (inbound or outbound)
is active at a time.

- **Outbound** (pipe or CLI process): acquires the lock before
  reading current data; holds it through commit (or cleanup on
  failure)
- **Inbound** (daemon handling peer request): acquires the lock
  before processing; if held, responds Busy without processing

The lock is file-based (`flock(2)` on `SYNC_LOCK_PATH`) because
multiple OS processes need to coordinate: the long-lived daemon
handles inbound sync, while each pipe or CLI invocation is a
separate short-lived process that initiates outbound sync.
Acquisition is non-blocking: if the lock is held, pipe/CLI
processes exit with EX_TEMPFAIL (Postfix retries), and the daemon's
inbound handler responds Busy (peer retries).

On process death, `flock` releases automatically. Crash recovery
(see below) can therefore acquire the lock without risk of
deadlock from a dead holder.


## Storage Requirements

The protocol requires a storage implementation providing three
operations:

- **read()**: return the current data in canonical form
- **fingerprint(data)**: return a fingerprint of the data (an opaque
  type comparable for equality; same data must always produce the same
  fingerprint, likely a hash)
- **write(data)**: replace the current data and perform any necessary
  post-write actions

The sync protocol does not access data directly. It calls these
operations. It never interprets data contents or computes fingerprints
itself.

Canonicalization (ensuring the same logical content always produces
the same bytes) is the application's responsibility, handled within
`read()` and the prepare step.


## Overview

Simplified two-phase commit with an idempotent responder:

1. Initiator acquires the exclusive lock
2. Initiator reads current data, prepares new content, obtains
   fingerprints
3. Initiator sends expected fingerprint and new content to responder
4. Responder verifies fingerprints, applies change, responds
5. Initiator commits locally on success
6. Initiator releases the lock

New content must be prepared after acquiring the lock and reading the
current data, to prevent races between reading and sending.

If the initiator crashes after the responder commits, the initiator
simply resends. The responder recognizes the change is already applied
and responds accordingly.


## Request and Response

### Request (Initiator -> Responder)

The initiator sends:

- **expected_fingerprint**: fingerprint of the current data, as the
  initiator believes both peers have it
- **new_content**: the complete new data


### Response (Responder -> Initiator)

One of:

- **Committed**: change applied successfully
- **AlreadyDone**: responder already has this content
- **Busy**: responder is currently handling another transaction
- **Mismatch**: responder's current data doesn't match
  expected_fingerprint (data has diverged; requires intervention
  outside the protocol)
- **Error**: something else went wrong (with a reason)

Serialization of these types to a wire format is not specified
by this protocol. The application and transport determine the
encoding.


## Responder Logic

The responder's handler is called by the transport when a request
arrives.

```
if !try_acquire_lock():
    -> Busy

current_data = storage.read()
current_fp = storage.fingerprint(current_data)
new_fp = storage.fingerprint(new_content)

# Check order matters: AlreadyDone must come first.
# During crash recovery the initiator resends with a stale
# expected_fingerprint, but new_content already matches.
# Checking new_fp first gives the correct AlreadyDone response.

if current_fp == new_fp:
    -> AlreadyDone
else if current_fp == expected_fingerprint:
    storage.write(new_content)
    -> Committed
else:
    -> Mismatch

# Lock released when handler returns.
```


## Initiator Flow

### Normal Operation

1. Acquire exclusive lock (fails if locally busy)
2. Check for stale transaction files; handle recovery first
3. Read current data via `storage.read()`
4. Prepare new content (application-specific, under the lock)
5. Compute `expected_fingerprint` via `storage.fingerprint()`
6. Persist transaction to disk (see Transaction State)
7. Mark transaction as sent (before any network activity)
8. Send request via transport, receive response
9. On **Committed** or **AlreadyDone**:
   - Write new content via `storage.write()`
   - Remove transaction file
10. On **Busy**: remove transaction file, report to caller
11. On **Mismatch**: report to caller, remove transaction file
12. On other error: report to caller, remove transaction file
13. Release lock


### On Error

Any failure (prepare callback, transport, storage) follows the same
rule: clean up based on how far the transaction got.

- **Before transaction file exists** (steps 1-5): release lock, report
  error to caller. Nothing to clean up on disk.
- **Transaction file exists, not yet marked sent** (step 6): remove
  transaction file, release lock, report error to caller.
- **After transaction is marked sent** (steps 7-8): leave transaction
  file for crash recovery, release lock, report error to caller.


### On Local Commit Failure (step 9)

If `storage.write()` fails after the responder has already committed,
the peers have diverged. Remove the transaction file, release the
lock, and report the failure to the caller for manual resolution (same
as a Mismatch -- the next sync attempt will detect the divergence).


## Transaction State

| State  | Meaning                               |
|--------|---------------------------------------|
| IDLE   | No transaction in progress            |
| STAGED | Transaction persisted, not yet sent   |
| SENT   | Sent or ready to send                 |

The staged state exists only briefly before being marked sent.
The transition to sent happens before any network activity, so
a crash after sending always leaves the transaction in the sent
state (never staged with data potentially in flight).

Transaction files must persist the expected fingerprint and new
content. They must be identifiable as owned by a specific
process (for stale transaction detection). The format and any
additional metadata are implementation choices.


## Collision Handling

The file-based exclusive lock is the primary exclusion mechanism:

- Local outbound in progress, peer sends request: lock is held,
  responder replies Busy
- Inbound request being handled, local outbound attempted: lock is
  held, pipe/CLI exits EX_TEMPFAIL
- Two pipe processes on the same server: one acquires the lock,
  the other exits EX_TEMPFAIL (Postfix retries later)
- Both peers initiate simultaneously: both see the other as busy,
  natural retry timing resolves

Transaction files serve crash recovery only (see below), not
mutual exclusion.


## Crash Recovery

### Principle

The responder is idempotent. Recovery is: **resend**.


### Recovery Table

| Found State    | Recovery Action                                  |
|----------------|--------------------------------------------------|
| Stale staged   | Delete (never reached peer, no consistency risk) |
| Stale sent     | Resend to peer, commit or fail based on response |

"Stale" means the owning process is no longer running. Since
`flock` releases on process death, the lock is always available
for recovery.

Recovery runs under the lock: acquire (blocking), resend, commit
or fail, release.


## Implementation Note

The Rust implementation should be generic. The sync module makes no
mention of what the data represents. Data-specific logic (parsing,
canonicalization, fingerprint algorithm, post-write actions,
serialization format) belongs in the storage implementation and
application layer.
