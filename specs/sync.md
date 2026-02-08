# Sync Protocol

## Purpose

Synchronize a blob of data between exactly two peers so both maintain
identical content. When one peer modifies its data, the change
propagates to the other.

This is a two-way protocol between two symmetrical peers. Either
can initiate as the client, with the other responding as the
server.

The protocol is indifferent to what the data represents. It needs
only to be sendable as a blob and hashable.


## Transport Requirements

This protocol requires a transport that provides:

1. **Exclusive lock**: the application can hold a lock that
   prevents both inbound and outbound sessions while held;
   inbound sessions auto-acquire the lock for their duration
2. **Request-response exchange**: send one message within the
   lock, receive one reply
3. **Peer authentication**: each side knows it is talking to the
   correct peer
4. **Distinct error conditions**: peer unreachable vs. peer busy
   vs. locally busy vs. other failures

The exclusive lock must cover two sources of concurrent access:

1. A locally initiated transaction (this peer as client) -- the
   application holds the lock from before staging through commit
2. A remotely initiated transaction (this peer as server) -- the
   transport auto-acquires the lock for the handler's duration

The reference transport is described in `communications.md`, but
any implementation meeting these requirements is suitable
(including in-memory channels for testing).


## Storage Requirements

The application provides two operations:

- **read_current()**: return the current data, in a canonical form
  suitable for hashing (the same logical content must always
  produce the same hash)
- **write(data)**: replace the current data and perform any
  necessary post-write actions

The sync protocol does not read or write data directly. It
calls these operations.

## Overview

Simplified two-phase commit with an idempotent responder:

1. Initiator acquires the transport's exclusive lock
2. Initiator reads current data, prepares new content, computes
   expected hash
3. Initiator sends expected hash and new content to responder
4. Responder verifies hashes, applies change, responds
5. Initiator commits locally on success
6. Initiator releases the lock

New content must be prepared after acquiring the lock and reading
the current data, to prevent races between reading and sending.

If the initiator crashes after the responder commits, the
initiator simply resends. The responder recognizes the change is
already applied and responds accordingly.

## Messages

### Request (Initiator -> Responder)

```json
{
  "transaction_id": "UUID (for debugging/correlation)",
  "type": "transaction",
  "expected_hash": "SHA-256 of current data",
  "new_content": "the new data"
}
```

`expected_hash` is what the initiator believes both peers'
data currently hashes to. `new_content` is the desired state
after the transaction.

### Responses (Responder -> Initiator)

**Committed** -- change applied successfully:
```json
{"transaction_id": "UUID", "type": "committed"}
```

**Already done** -- responder already has this content:
```json
{"transaction_id": "UUID", "type": "already_done"}
```

**Error**:
```json
{
  "transaction_id": "UUID",
  "type": "error",
  "code": "hash_mismatch|invalid|internal",
  "message": "Human-readable description"
}
```

## Responder Logic

The responder's handler is called by the transport while the
exclusive lock is held (auto-acquired for inbound sessions).

```
current_hash = SHA-256(storage.read_current())

if current_hash == SHA-256(new_content):
    -> "already_done"
else if current_hash == expected_hash:
    storage.write(new_content)
    -> "committed"
else:
    -> "hash_mismatch" error
```

No "busy" check is needed here. The transport's exclusive lock
guarantees that the handler is never called while a local
transaction is in progress.

`hash_mismatch` means the peers' data has diverged unexpectedly
(manual edit, failed previous sync). This requires intervention
outside the protocol.

## Initiator Flow

### Normal Operation

1. Acquire transport exclusive lock (fails if busy)
2. Check for stale transaction files; handle recovery first
3. Read current data via storage
4. Prepare new content (application-specific, under the lock)
5. Compute `expected_hash` = SHA-256 of current data
6. Write staged transaction file
7. Rename staged -> sent (before any network activity)
8. Send request via transport, receive response
9. On `committed` or `already_done`:
   - Write new content via storage
   - Delete sent file
10. On `hash_mismatch`: report to caller, delete sent file
11. On other error: report to caller, delete sent file
12. Release lock

### On Transport Error

- **Before sent file exists** (steps 1-6): delete staged file,
  release lock, report error to caller
- **After sent file exists** (steps 7-8): leave sent file for
  crash recovery, release lock, report error to caller

## Transaction State

| State  | Artifact           | Meaning                        |
|--------|--------------------|--------------------------------|
| IDLE   | none               | No transaction in progress     |
| STAGED | `staged.PID_xxxxx` | Prepared, not yet sent         |
| SENT   | `sent.PID_xxxxx`   | Sent or ready to send          |

The staged file exists only briefly before being renamed to sent.
The rename happens before any network activity, so a crash after
sending always leaves a sent file (never a staged file with data
in flight).

The PID identifies the owning process, used to detect crashes.

### Transaction File Format

```json
{
  "created": "ISO-8601 timestamp",
  "expected_hash": "SHA-256 hex string",
  "new_content": "the new data"
}
```

Same format for both staged and sent files.

## Collision Handling

The transport's exclusive lock is the primary exclusion mechanism.
All collision scenarios are handled at the transport level:

- Local transaction in progress, peer connects: lock is held,
  transport rejects with "busy"
- Inbound request being handled, local transaction attempted:
  lock is held, acquire fails with "locally busy"
- Both peers initiate simultaneously: both see the other as busy,
  natural retry timing resolves

The staged/sent files serve crash recovery only (see below),
not mutual exclusion.

## Crash Recovery

### Principle

The responder is idempotent. Recovery is: **resend the sent
file**.

### Recovery Table

| Found State    | Recovery Action                                  |
|----------------|--------------------------------------------------|
| Stale `staged` | Delete (never reached peer, no consistency risk) |
| Stale `sent`   | Resend to peer, commit or fail based on response |

"Stale" means the PID in the filename does not correspond to a
running process. The transport's exclusive lock is in-memory and
dies with the process, so it is always free on recovery.

Recovery runs under the lock: acquire, resend, commit or fail,
release.

## Implementation Note

The Rust implementation should be generic. The sync module makes
no mention of what the data represents. Data-specific logic
(parsing, normalization, post-write actions) belongs in the
storage implementation provided by the application.
