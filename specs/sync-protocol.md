# Sync Protocol Specification

## Overview

This document specifies the synchronization protocol for managing email
aliases across two geographically separated mail servers. Both servers
maintain identical alias files. The protocol ensures eventual consistency
while handling network failures, server crashes, and concurrent requests.

Changes must be applied to both servers atomically - if either fails, the
operation fails. In some cases the requestor receives a "try again" error.
The administrator is only notified for errors that cannot be handled
automatically. For email-triggered requests, the administrator is notified
of errors. For CLI usage, errors are returned directly to the CLI user (on
the assumption that the administrator *is* the one using the CLI).

## Goals

- **Atomicity**: Either both servers have the alias or neither does (with bounded inconsistency window)
- **Consistency**: Servers converge to the same state
- **Durability**: Committed transactions survive crashes
- **Simplicity**: Minimal state, human-triggered retry on collision

## Architecture

```
+-------------------+                    +-------------------+
|     Server A      |                    |     Server B      |
|                   |                    |                   |
|  +-------------+  |                    |  +-------------+  |
|  | Mail Server |  |                    |  | Mail Server |  |
|  | (Postfix)   |  |                    |  | (Postfix)   |  |
|  +-------------+  |                    |  +-------------+  |
|        |          |                    |        |          |
|  +-------------+  |      TLS/TCP       |  +-------------+  |
|  | Sync Client |<-|----  mutual  ---->|  | Sync Server |  |
|  | (initiator) |  |      auth         |  | (responder) |  |
|  +-------------+  |                    |  +-------------+  |
|        |          |                    |        |          |
|  +-------------+  |                    |  +-------------+  |
|  | Watchdog    |  |                    |  | Watchdog    |  |
|  | (recovery)  |  |                    |  | (optional)  |  |
|  +-------------+  |                    |  +-------------+  |
+-------------------+                    +-------------------+
```

Both servers are symmetrical—either can receive alias creation requests and initiate sync to the other.

## Entry Points

**Email-triggered** (initial implementation):
- Limited to adding new aliases
- Single operation, immediate sync

**CLI on server** (future):
- Full verb set
- Operations staged locally, then committed as a batch
- Reduces round-trips for multiple edits

## Verbs

Operations that can be performed on the alias file:

- `add(alias, destination, description)` - create new entry
- `delete(alias)` - remove entry (future)
- `modify-destination(alias, new_destination)` - change right-hand side (future)
- `modify-comment(alias, new_description)` - change metadata (future)

Initial implementation supports `add` only. The design should accommodate
other verbs without redesign. Note: the protocol between servers
communicates the whole file's new value, not individual verbs.

## Conflict Detection

Before accepting an `add` operation, check that the alias doesn't already
exist in any alias source that Postfix is configured to use.

Query Postfix for its configured alias sources:

    postconf alias_maps

This returns the list of sources Postfix consults when delivering mail.
Parse this to determine which files to check for conflicts. If our managed
file (`auto_aliases`) is not in this list, that is an error condition.

If conflict found, reject with details:
- Which file contains the existing alias
- Creation date and description (if from auto_aliases)

This is a read-only check. The program never modifies files other than
auto_aliases.

## Sync Verification

To detect unexpected divergence between the two servers' auto_aliases files:

1. Initiating server reads and normalizes its alias file
2. Computes SHA-256 hash of normalized content
3. Applies the change locally, producing new file content
4. Sends to remote: expected hash + complete new file content
5. Remote normalizes its current file, computes hash
6. If hashes match: accept new file content, respond success
7. If hashes mismatch: reject, alert administrator

This catches:
- Manual edits on one server
- Failed previous syncs
- File corruption

Mismatches require manual resolution by the administrator.

## Normalization

Both servers must normalize identically for hash comparison to work.
Normalization rules (to be defined precisely):

- Consistent whitespace and blank lines
- Consistent field formatting
- Unknown/unparsed content preserved but in predictable form

## Transport Layer

- **Protocol**: TLS 1.3 over TCP
- **Authentication**: Mutual TLS (mTLS) with client certificates
- **Port**: Configurable, default TBD
- **Message format**: Length-prefixed JSON

### Message Framing

```
+----------------+------------------+
| Length (4 bytes, big-endian)     |
+----------------+------------------+
| JSON payload (Length bytes)      |
+----------------------------------+
```

## Transaction States

### Initiator (A) States

| State | Description | On-Disk Artifact |
|-------|-------------|------------------|
| IDLE | No transaction in progress | None |
| STAGED | Transaction prepared, not yet sent | `staged` file |
| CONNECTING | Opening TCP to responder | `staged` file |
| CONNECTED | TCP established, awaiting last_commit | `staged` file |
| RESOLVING | Processing responder's last_commit | `staged` file (possibly `sent` file from prior crash) |
| SENDING | Transmitting transaction | `sent` file (moved from `staged`) |
| WAITING | Awaiting responder's confirmation | `sent` file |
| CONFIRMING | Received confirmation, committing locally | `sent` file |
| CLEANUP | Commit done, deleting sent file | `sent` file (briefly) |

### Responder (B) States

| State | Description | On-Disk Artifact |
|-------|-------------|------------------|
| IDLE | No connection, no pending work | None (or `unacked` flag cleared) |
| CONNECTED | Inbound connection accepted, sent last_commit | None |
| PROCESSING | Received request, validating and staging | None |
| COMMITTED | Committed to disk, sent confirmation | `unacked` flag set |
| UNACKED | Connection closed, awaiting acknowledgment | `unacked` flag set |

## Protocol Phases (Normal Operation)

The following table shows the interlocking states of both servers at each phase,
including observable artifacts and behavior when new requests or connections arrive.

```
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
| Phase | A's state   | A's details                 | B's state   | B's details                 | New request on A | New TCP from B to A |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   1   | IDLE        | nothing                     | IDLE        | nothing                     | accept           | accept              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   2   | STAGED      | staged file on disk         | IDLE        | nothing                     | reject           | reject (A busy)     |
|       |             | contains full transaction   |             |                             | "try again"      | "try again"         |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   3   | CONNECTING  | staged file on disk         | IDLE        | nothing                     | reject           | reject (A busy)     |
|       |             | TCP SYN in flight           |             |                             | "try again"      | "try again"         |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   4   | CONNECTED   | staged file on disk         | CONNECTED   | inbound TCP open            | reject           | B won't try         |
|       |             | TCP established             |             | B sends: "last_commit: X"   | "try again"      | (busy)              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   5   | RESOLVING   | check B's last_commit       | CONNECTED   | waiting                     | reject           | B won't try         |
|       |             | if A has sent file for X:   |             |                             | "try again"      | (busy)              |
|       |             |   commit X locally, delete  |             |                             |                  |                     |
|       |             | if A has sent file for Y:   |             |                             |                  |                     |
|       |             |   resend Y (B missed it)    |             |                             |                  |                     |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   6   | SENDING     | move staged -> sent file    | CONNECTED   | waiting                     | reject           | B won't try         |
|       |             | send transaction to B       |             |                             | "try again"      | (busy)              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   7   | WAITING     | sent file on disk           | PROCESSING  | received request            | reject           | B won't try         |
|       |             | awaiting B's response       |             | validating, staging         | "try again"      | (busy)              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   8   | WAITING     | sent file on disk           | COMMITTED   | committed to disk           | reject           | B won't try         |
|       |             | awaiting B's response       |             | sends: "committed: Y"       | "try again"      | (busy)              |
|       |             |                             |             | sets unacked flag           |                  |                     |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|   9   | CONFIRMING  | received "committed: Y"     | COMMITTED   | unacked flag set            | reject           | B won't try         |
|       |             | committing locally          |             | connection still open       | "try again"      | (busy)              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|  10   | CLEANUP     | commit done                 | UNACKED     | connection closed           | accept           | B won't try         |
|       |             | deleting sent file          |             | unacked flag still set      |                  | (busy)              |
|       |             | closing TCP                 |             | waiting for A to ack        |                  |                     |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|  11   | IDLE        | nothing                     | UNACKED     | unacked flag set            | accept           | B won't try         |
|       |             |                             |             | waiting for A to reconnect  |                  | (busy)              |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
|  12   | (next conn) | A connects, receives        | IDLE        | A's connection includes     | (normal)         | (normal)            |
|       |             | "last_commit: Y", already   |             | implicit ack of Y           |                  |                     |
|       |             | has Y, so just proceeds     |             | B clears unacked flag       |                  |                     |
+-------+-------------+-----------------------------+-------------+-----------------------------+------------------+---------------------+
```

### Key Observations

- **Phases 2-9**: A rejects new local requests (staged or sent file exists)
- **Phases 4-11**: B rejects incoming TCP from A (busy with connection or unacked)
- **Phases 2-3**: A rejects incoming TCP from B (staged file exists, A about to initiate)
- **Phase 10**: A can accept new requests (commit done, just cleaning up)
- **Phase 11**: B remains busy until A acknowledges via next connection

## Message Definitions

### Initiator to Responder

#### Transaction Request
```json
{
  "type": "transaction",
  "id": "uuid-v4",
  "expected_hash": "sha256-of-normalized-current-file",
  "new_file_content": "complete new alias file content"
}
```

#### No-Op (Recovery Connection)
```json
{
  "type": "noop"
}
```

### Responder to Initiator

#### Last Commit (sent immediately on connection)
```json
{
  "type": "last_commit",
  "id": "uuid-v4-or-null"
}
```

#### Committed Confirmation
```json
{
  "type": "committed",
  "id": "uuid-v4"
}
```

#### Error
```json
{
  "type": "error",
  "code": "busy|invalid|hash_mismatch|internal",
  "message": "Human-readable description"
}
```

## Collision Handling

When a server has a pending transaction (staged or sent file exists) and receives either:
- A new local alias request, or
- An incoming TCP connection from the other server

It rejects with a "busy" error. The human requestor receives a "please try again later" message.

### Collision Rules by Phase

```
+-------+-------------+------------------+---------------------+
| Phase | A's state   | New request on A | New TCP from B to A |
+-------+-------------+------------------+---------------------+
|   1   | IDLE        | accept           | accept              |
+-------+-------------+------------------+---------------------+
|   2   | STAGED      | reject           | reject (A busy)     |
|       |             | "try again"      | "try again"         |
+-------+-------------+------------------+---------------------+
|   3   | CONNECTING  | reject           | reject (A busy)     |
|       |             | "try again"      | "try again"         |
+-------+-------------+------------------+---------------------+
|  4-9  | CONNECTED   | reject           | B won't try         |
|       | through     | "try again"      | (B is busy with     |
|       | CONFIRMING  |                  |  inbound conn)      |
+-------+-------------+------------------+---------------------+
|  10   | CLEANUP     | accept           | B won't try         |
|       |             |                  | (B has unacked)     |
+-------+-------------+------------------+---------------------+
|  11   | IDLE        | accept           | B won't try         |
|       | (A done,    |                  | (B has unacked)     |
|       |  B unacked) |                  |                     |
+-------+-------------+------------------+---------------------+
```

### Deadlock Prevention

Potential deadlock scenario:
```
T1: A receives alias request, creates staged file
T2: B receives alias request, creates staged file
T3: A tries to connect to B -> rejected (B has staged file)
T4: B tries to connect to A -> rejected (A has staged file)
... both stuck ...
```

Resolution: Both users receive "busy, try again" and must retry manually.
Human retry timing provides natural randomization, breaking the deadlock.

This approach:
- Avoids deadlock (no retry loops, no priority negotiation)
- Uses human-initiated retry as natural randomization
- Keeps state machine simple
- Collision window is small (both must stage at nearly the same moment)

## Failure Recovery

### Failure Scenarios by Phase

The following table shows what happens when failures occur at each phase,
the state left on disk, and how recovery proceeds.

```
+---------------+------------------+------------------+------------------+----------------------------------------+
| Failure Point | A's Disk State   | B's Disk State   | Consistent?      | Recovery Action                        |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 1       | nothing          | nothing          | YES              | Clean, no action needed                |
| (IDLE)        |                  |                  |                  |                                        |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 2       | staged file      | nothing          | YES              | User must retry (staged file deleted   |
| (STAGED)      |                  |                  |                  | on crash, or user retries manually)    |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 3       | staged file      | nothing          | YES              | User must retry                        |
| (CONNECTING)  |                  |                  |                  |                                        |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 4-5     | staged file      | nothing          | YES              | User must retry                        |
| (CONNECTED,   |                  |                  |                  |                                        |
|  RESOLVING)   |                  |                  |                  |                                        |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 6       | sent file        | nothing          | YES (but pending)| Watchdog detects stale sent file,      |
| (SENDING)     |                  |                  |                  | triggers recovery, A resends           |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 7       | sent file        | nothing          | YES (but pending)| Watchdog triggers recovery, A resends  |
| (WAITING,     |                  | (processing but  |                  |                                        |
|  B processing)|                  |  not committed)  |                  |                                        |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 8       | sent file        | committed        | NO - B ahead     | Watchdog triggers recovery,            |
| (WAITING,     |                  | unacked flag set |                  | B reports last_commit matches,         |
|  B committed) |                  |                  |                  | A commits locally                      |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 9       | sent file        | committed        | NO - B ahead     | Watchdog triggers recovery,            |
| (CONFIRMING)  |                  | unacked flag set |                  | A commits locally                      |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 10      | sent file (brief)| unacked flag set | Transitioning    | A completes cleanup on restart,        |
| (CLEANUP)     |                  |                  |                  | or watchdog handles it                 |
+---------------+------------------+------------------+------------------+----------------------------------------+
| Phase 11      | nothing          | unacked flag set | YES (both have   | Next normal connection clears          |
| (IDLE/UNACKED)|                  |                  | the data)        | B's unacked flag                       |
+---------------+------------------+------------------+------------------+----------------------------------------+
```

### Critical Insight: Failure Direction

All inconsistent failure states result in "B committed, A did not commit."
There is NO scenario where A commits but B does not, because:
1. A only commits after receiving B's "committed" message
2. B only sends "committed" after B has durably committed

This predictable failure direction simplifies recovery: A always catches up to B.

### Recovery Protocol (A's Watchdog)

The watchdog runs on A's server side and periodically checks for stale state:

```
every 1 minute:
    if sent_file exists
       AND sent_file.age > 5 minutes
       AND no sync client process running:

        invoke sync client with --recovery flag
```

### Recovery Connection Flow

```
+-------+-------------+-----------------------------+-------------+-----------------------------+
| Phase | A's state   | A's action                  | B's state   | B's action                  |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F1   | DEAD        | (A crashed, not running)    | UNACKED     | committed transaction Y     |
|       |             | sent file on disk for Y     |   or IDLE   | (or never received Y)       |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F2   | WATCHDOG    | watchdog detects:           | UNACKED     | unchanged                   |
|       | TRIGGERED   |  - sent file exists         |   or IDLE   |                             |
|       |             |  - age > 5 minutes          |             |                             |
|       |             |  - no client running        |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F3   | RECOVERY    | watchdog invokes client     | UNACKED     | unchanged                   |
|       | STARTING    | with --recovery flag        |   or IDLE   |                             |
|       |             | (no new transaction)        |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F4   | CONNECTED   | client connects to B        | CONNECTED   | B sends "last_commit: ?"    |
|       |             | sends no new transaction    |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F5a  | RESOLVING   | B says "last_commit: Y"     | CONNECTED   | waiting                     |
|       |             | matches A's sent file       |             |                             |
|       |             | A commits Y locally         |             |                             |
|       |             | A deletes sent file         |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F5b  | RESOLVING   | B says "last_commit: X"     | CONNECTED   | receives Y                  |
|       |             | does NOT match sent file Y  |             | processes and commits       |
|       |             | A resends Y from sent file  |             | sends "committed: Y"        |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  F6   | CLEANUP     | transaction resolved        | IDLE        | unacked cleared (if was Y)  |
|       |             | close connection            |             | or new unacked for Y        |
|       |             | delete sent file            |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
```

### B's Watchdog (Optional)

B cannot resolve `unacked` state without A connecting. B's watchdog can only:
- Log a warning if `unacked` flag is stale (e.g., > 1 hour)
- Alert an operator
- NOT automatically resolve (A must initiate)

```
+-------+-------------+-----------------------------+-------------+-----------------------------+
| Phase | A's state   | A's details                 | B's state   | B's details                 |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  B1   | IDLE        | nothing (or A is down)      | UNACKED     | unacked flag set            |
|       |  or busy    |                             |             | age > 1 hour (stale)        |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|  B2   |             |                             | UNACKED     | B's watchdog logs warning:  |
|       |             |                             |             | "unacked transaction Y      |
|       |             |                             |             |  pending for > 1 hour"      |
|       |             |                             |             | B cannot resolve alone      |
|       |             |                             |             | A must initiate connection  |
+-------+-------------+-----------------------------+-------------+-----------------------------+
```

## Batching (Future)

For CLI operations:
- Multiple operations staged locally
- Single "commit" sends complete file + expected hash
- Remote applies all or rejects all
- Reduces latency for multi-edit sessions

Email-triggered operations don't batch - each email is one `add`.

## File Formats

### Staged File (`/var/lib/alias-sync/staged`)

```json
{
  "id": "uuid-v4",
  "created": "2025-01-15T10:30:00Z",
  "expected_hash": "sha256-of-current-normalized-file",
  "new_file_content": "complete new alias file content"
}
```

### Sent File (`/var/lib/alias-sync/sent`)

Same format as staged file. Presence indicates transaction in flight.

### Unacked Flag (`/var/lib/alias-sync/unacked`)

```json
{
  "id": "uuid-v4",
  "committed_at": "2025-01-15T10:30:05Z"
}
```

Presence indicates B committed but hasn't received acknowledgment from A.

## Timing Parameters

| Parameter | Default | Description |
|-----------|---------|-------------|
| `connect_timeout` | 30 seconds | TCP connection timeout |
| `request_timeout` | 60 seconds | Full transaction timeout |
| `watchdog_interval` | 1 minute | How often watchdog checks for stale state |
| `stale_threshold` | 5 minutes | Sent file age before watchdog triggers recovery |
| `unacked_warning` | 1 hour | Unacked flag age before B logs warning |

## Security Considerations

- **Authentication**: mTLS ensures both servers verify each other's identity
- **Encryption**: TLS 1.3 protects all traffic
- **Authorization**: Only the peer server can connect (certificate pinning)
- **No secrets in transit**: Alias data is not sensitive, but integrity matters

## Open Questions

- Exact normalization rules
- Admin notification mechanism (email? log? both?)
- CLI interface design

## Revision History

| Date | Version | Description |
|------|---------|-------------|
| 2025-01-15 | 0.1 | Initial draft |
| 2025-02-02 | 0.2 | Added detailed interlocking state tables, failure recovery paths, collision handling |
| 2025-02-02 | 0.3 | Merged specs, incorporated corrections: whole-file sync (not verbs), Postfix query for alias sources, error handling clarifications |
