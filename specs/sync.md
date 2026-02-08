# Sync Protocol

## Purpose

Synchronize an alias file between two servers so both maintain
identical content. When one server modifies its file, the change
propagates to the other.

This protocol is two-way, between two, symmetrical servers. One can
initiate as the client and the other reply as the server, or the
reverse.

This we designed for synchronizing e-mail alias files, but the
protocol is actually indifferent to what kind of data it is. The data
being synchronized needs to be something that can be sent as a blob
and that can be hashed.

## Transport Requirements

This protocol requires a transport that provides:

1. **Request-response exchange**: send one message, receive one reply
2. **Session exclusion**: at most one exchange active at a time
3. **Peer authentication**: each side knows it is talking to the
   correct peer
4. **Distinct error conditions**: peer unreachable vs. peer busy
   vs. other failures
5. **Local hash conflict**: Local data hashes to a different value
   than the expected hash value.

Note: session-exclusion on a given server needs to exclude from two
sources. 

1. A sync transaction that has been initiated locally (this machine as
   the client), or
2. A Sync transaction that has been initiated remotely (this machine
   as the server).

The reference transport is described in `communications.md`, but
any implementation meeting these requirements is suitable (including
in-memory channels for testing).

## Overview

Simplified two-phase commit with an idempotent responder:

1. Initiator prepares new file content and records expected current
   state
2. Initiator sends both to responder
3. Responder verifies state, applies change, responds
4. Initiator commits locally on success

If the initiator crashes after the responder commits, the initiator
simply resends. The responder recognizes the change is already
applied and responds accordingly.

## Messages

### Request (Initiator -> Responder)

```json
{
  "transaction_id": "UUID (for debugging/correlation)",
  "type": "transaction",
  "expected_hash": "SHA-256 of normalized current alias file",
  "new_file_content": "complete new alias file content"
}
```

`expected_hash` is what the initiator believes both files currently
contain. `new_file_content` is the desired state after the
transaction.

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
  "code": "hash_mismatch|busy|invalid|internal",
  "message": "Human-readable description"
}
```

## Responder Logic

```
if local transaction is staged (live PID):
    -> "busy" error
else:
    current = SHA-256(normalize(local alias file))
    if current == SHA-256(new_file_content):
        -> "already_done"
    else if current == expected_hash:
        write new_file_content to alias file
        run newaliases
        -> "committed"
    else:
        -> "hash_mismatch" error
```

The `busy` check protects a local pending transaction whose
expected_hash is based on the current file. Accepting an inbound
change would invalidate it.

Note that the transport's session exclusion handles the
connection-level case (peer already connected). This application-
level `busy` covers the pre-connection window where a transaction
is locally staged but no session exists yet.

`hash_mismatch` means the files have diverged (manual edit, failed
sync). Administrator must resolve manually.

## Initiator Flow

### Normal Operation

1. Check for pending recovery (stale staged/sent files); handle
   first
2. Read and normalize the alias file
3. Compute `expected_hash` = SHA-256 of normalized content
4. Apply the requested change in memory -> `new_file_content`
5. Write `staged.PID_xxxxx` file
6. Request a transport session (fails if transport is busy)
7. Rename staged -> `sent.PID_xxxxx`
8. Send request, receive response
9. On `committed` or `already_done`:
   - Write `new_file_content` to alias file
   - Run `newaliases`
   - Delete sent file
   - Send confirmation email
10. On `hash_mismatch`: alert administrator, delete sent file
11. On `busy`: delete staged/sent file, report "try again" to user

### On Transport Error

- **Before sent file exists** (steps 1-6): delete staged file,
  report error to user suggesting retry
- **After sent file exists** (steps 7-8): leave sent file for
  daemon recovery (see below)

## Transaction State

| State  | Artifact           | Meaning                        |
|--------|--------------------|--------------------------------|
| IDLE   | none               | No transaction in progress     |
| STAGED | `staged.PID_xxxxx` | Prepared, not yet sent         |
| SENT   | `sent.PID_xxxxx`   | Transmitted, awaiting response |

The PID identifies the owning process, used by the daemon to detect
crashes.

### File Format

```json
{
  "created": "ISO-8601 timestamp",
  "expected_hash": "SHA-256 hex string",
  "new_file_content": "complete new alias file content"
}
```

Same format for both staged and sent files.

## Collision Handling

Before starting a new transaction, the initiator checks for existing
staged or sent files:

- **Live PID**: reject new request ("try again later")
- **Dead PID**: treat as crash recovery (see below)

The transport's session exclusion handles connection-level
collisions. The staged/sent file check handles the pre-connection
window where a transaction is locally in progress but no session
exists yet.

### Deadlock Scenario

Both servers stage simultaneously. Both try to connect. Both see
the other as busy (transport-level or application-level). Both
users get "try again." Human retry timing provides natural
randomization.

## Crash Recovery

### Principle

The responder is idempotent. Recovery is: **resend the sent file**.

### Recovery Table

| Found State    | Recovery Action                                  |
|----------------|--------------------------------------------------|
| Stale `staged` | Delete (never reached peer, no consistency risk) |
| Stale `sent`   | Resend to peer, commit or fail based on response |

"Stale" means the PID in the filename does not correspond to a
running process.

### Daemon Monitoring

The daemon watches the transaction file directory:

1. New sent file appears -> start a timer (~2x typical transaction)
2. Sent file disappears within timer -> done
3. Timer fires, PID alive -> process is wedged, kill it
4. Timer fires, PID dead -> orphan
5. Launch new client to retry from the sent file
6. If peer unreachable, back off retries (max interval: 5 minutes)

## Normalization

Both peers must normalize identically for hash comparison. See
`alias-file-format.md`. Summary:

- Alias lines: RHS targets grouped by type, alphabetized within
  groups, minimal whitespace
- Metadata comments: preserved as-is
- Other content: preserved verbatim

Note: This matters in our use, but from a protocol perspective all we
care about is that the data be hasable.

## Conflict Detection (Pre-Transaction)

Before accepting an `add`, query Postfix for configured alias
sources (`postconf alias_maps`) and check each for the proposed
alias. Reject with details if found. This is a read-only check.



## Verbs

Initial implementation: `add` only. The sync protocol transmits
complete file content, not individual operations, so new verbs
don't change the protocol.


## Future: Batching

CLI may stage multiple changes locally, then commit as one
transaction. The sync protocol is unchanged -- it always sends
the complete file.


## Implementation Note

The Rust implementation should be generic, that is, it doesn't make
any mention of e-mail or aliases, etc.

