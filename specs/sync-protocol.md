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
|  | Sync Client |  |<---  mutual   ---->|  | Sync Server |  |
|  | (initiator) |  |      auth          |  | (responder) |  |
|  +-------------+  |                    |  +-------------+  |
|        |          |                    |        |          |
|  +-------------+  |                    |                   |
|  | Watchdog    |  |                    |                   |
|  | (recovery)  |  |                    |                   |  <- should match
|  +-------------+  |                    |                   |
+-------------------+                    +-------------------+
```

Both servers are symmetrical—either can receive alias creation
requests and initiate sync to the other.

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

## Protocol Summary

This is a symmetric system: either server can be the initiator.

It is a simplified two-phase commit where the initiator (A) prepares
everything and sends it to the responder (B). B checks it is okay. If
it is, B commits it, tells A it has committed, and when A hears that,
A also commits. Now we are consistent.

There there is a failure window: What if there is a problem between
when B commits and when A gets a confirmation and also commits? Server
A will be out of date.

Our approach: **make B's handling idempotent**. If A's transaction fails
partway through, A simply retries. B checks if the change was already
applied, and responds accordingly. 

This works because:

 - Each server has only one possible client (the other server).
 - Each client keeps track of attempted transactions and will resolve
   any pending transaction before attempting a new transaction.

## Sync Verification and Idempotent Handling

When A sends a transaction:

1. A reads and normalizes its alias file
2. A computes SHA-256 hash of normalized content (the "expected hash")
3. A applies the change locally (in memory), producing new file content
4. A sends to B: expected_hash + new_file_content

When B receives a transaction:

```
if hash(B's current file) == hash(new_file_content):
    respond "already_done"    # Report transaction was already applied
else if hash(B's current file) == expected_hash:
    apply new_file_content
    respond "committed"
else:
    respond "hash_mismatch"   # Conflict, needs manual resolution
```

When A receives B's response:
- `committed` or `already_done`: A commits locally (applies
  `new_file_content`)
- `hash_mismatch`: Alert administrator, do not commit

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
+-----------------------------------+
| Length (4 bytes, big-endian)      |
+-----------------------------------+
| JSON payload (Length bytes)       |
+-----------------------------------+
```

## Transaction States

### Initiator (A) States

| State      | Description                               | On-Disk Artifact |
|------------|-------------------------------------------|------------------|
| IDLE       | No transaction in progress                | None             |
| STAGED     | Transaction prepared, not yet sent        | `staged` file    |
| CONNECTING | Opening TCP to responder                  | `staged` file    |
| SENT       | Request transmitted, awaiting response    | `sent` file      |
| COMMITTING | Received confirmation, committing locally | `sent` file      |
| IDLE       | Done, cleaned up                          | None             |

### Responder (B) States

B is stateless between connections. During a connection:

| State      | Description                        |
|------------|------------------------------------|
| CONNECTED  | Inbound connection accepted        |
| PROCESSING | Received request, checking hashes  |
| DONE       | Sent response, connection closing  |

Note: B does not need to track "last_commit" or "unacked" state because
B's handling is idempotent based on file content.

## Protocol Phases (Normal Operation)

```
+-------+-------------+-----------------------------+-------------+-----------------------------+
| Phase | A's state   | A's details                 | B's state   | B's details                 |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   1   | IDLE        | nothing                     | IDLE        | nothing                     |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   2   | STAGED      | staged file on disk         | IDLE        | nothing                     |
|       |             | contains new file content   |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   3   | CONNECTING  | staged file on disk         | IDLE        | nothing                     |
|       |             | TCP SYN in flight           |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   4   | SENT        | moved staged -> sent file   | CONNECTED   | connection accepted         |
|       |             | request transmitted         | PROCESSING  | checking hashes             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   5   | SENT        | awaiting response           | PROCESSING  | hash matched expected,      |
|       |             |                             |             | applying new content        |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   6   | COMMITTING  | received "committed"        | DONE        | sent response               |
|       |             | committing locally          |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
|   7   | IDLE        | deleted sent file           | IDLE        | connection closed           |
|       |             | transaction complete        |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
```

## Message Definitions

### Initiator to Responder

#### Transaction Request
```json
{
  "type": "transaction",
  "expected_hash": "sha256-of-normalized-current-file",
  "new_file_content": "complete new alias file content"
}
```

### Responder to Initiator

#### Committed
```json
{
  "type": "committed"
}
```

#### Already Done
```json
{
  "type": "already_done"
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

```
+----------------+------------------+---------------------+
| A's state      | New request on A | New TCP from B to A |
+----------------+------------------+---------------------+
| IDLE           | accept           | accept              |
+----------------+------------------+---------------------+
| STAGED or SENT | reject           | reject (A busy)     |
|                | "try again"      | "try again"         |
+----------------+------------------+---------------------+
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

## Failure Recovery

### Failure Scenarios

| Failure Point                | A's Disk State | B's State         | Recovery                               |
|------------------------------|----------------|-------------------|----------------------------------------|
| Before SENT                  | staged file    | unchanged         | User must retry                        |
| After SENT, B didn't receive | sent file      | unchanged         | Watchdog resends, B applies normally   |
| After SENT, B committed      | sent file      | has new content   | Watchdog resends, B says `already_done`|
| After A received response    | sent file      | has new content   | A completes commit on restart          |

### Key Insight: Idempotent Recovery

Because B's handling is idempotent, A's recovery strategy is simple:
**If sent file exists, resend it.**

B will respond:
- `committed` if it needed to apply the change
- `already_done` if it already has the change
- `hash_mismatch` if something else changed (needs manual intervention)

Either `committed` or `already_done` means A should commit locally.

### Recovery Protocol

The watchdog each server periodically checks for stale state:

```
every 1 minute:
    if sent_file exists
       AND sent_file.age > 5 minutes
       AND no sync client process running:

        invoke sync client with --recovery flag
```

The recovery client simply reads the sent file and resends the transaction.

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
  "created": "2025-01-15T10:30:00Z",
  "expected_hash": "sha256-of-current-normalized-file",
  "new_file_content": "complete new alias file content"
}
```

### Sent File (`/var/lib/alias-sync/sent`)

Same format as staged file. Presence indicates transaction in flight.

## Timing Parameters

| Parameter            | Default    | Description                                         |
|----------------------|------------|-----------------------------------------------------|
| `connect_timeout`    | 30 seconds | TCP connection timeout                              |
| `request_timeout`    | 60 seconds | Full transaction timeout                            |
| `watchdog_interval`  | 1 minute   | How often watchdog checks for stale state           |
| `stale_threshold`    | 5 minutes  | Sent file age before watchdog triggers recovery     |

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

| Date       | Version | Description                                                                                          |
|------------|---------|------------------------------------------------------------------------------------------------------|
| 2025-01-15 | 0.1     | Initial draft                                                                                        |
| 2025-02-02 | 0.2     | Added detailed interlocking state tables, failure recovery paths, collision handling                 |
| 2025-02-02 | 0.3     | Merged specs, incorporated corrections: whole-file sync (not verbs), Postfix query for alias sources |
| 2025-02-02 | 0.4     | Simplified: idempotent B handling, removed last_commit/unacked tracking, recovery is just resend     |
