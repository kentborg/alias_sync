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

- **Atomicity**: Either both servers have the alias or neither does
  (with bounded inconsistency window)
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
|  | Sync Client |  |<---  mutual   ---->|  | Sync Client |  |
|  | and Server  |  |      auth          |  | and Server  |  |
|  +-------------+  |                    |  +-------------+  |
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
- `modify-alias(old_alias, new_alias)` - change left-hand side (future)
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
file (`/var/lib/alias_sync/auto_aliases`) is not in this list, that is an
error condition.

If conflict found, reject with details:
- Which file contains the existing alias
- Creation date and description (if from our file)

This is a read-only check. The program never modifies files other than
`/var/lib/alias_sync/auto_aliases`.

## Protocol Summary

This is a symmetric system: either server can be the initiator.

It is a simplified two-phase commit where the initiator (A) prepares
everything and sends it to the responder (B). B checks it is okay. If
it is, B commits it, tells A it has committed, and when A hears that,
A also commits. Now we are consistent.

There is a failure window: What if there is a problem between when B
commits and when A gets a confirmation and also commits? Server A will
be out of date.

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
Our file is fully normalized on every write. See `alias-file-format.md`
for detailed rules. Summary:

- Alias lines: RHS targets grouped by type (addresses, files, commands,
  includes), alphabetized within each group
- Whitespace: minimal (single space after colon and commas), no trailing
  whitespace, spaces only (no tabs)
- Legacy aliases (without metadata): normalized like any other alias
- Non-functional content (stray comments, extra blank lines): preserved
  verbatim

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

| State      | Description                               | On-Disk Artifact       |
|------------|-------------------------------------------|------------------------|
| IDLE       | No transaction in progress                | None                   |
| STAGED     | Transaction prepared, not yet sent        | `staged.PID_xxxx` file |
| CONNECTING | Opening TCP to responder                  | `staged.PID_xxxx` file |
| SENT       | Request transmitted, awaiting response    | `sent.PID_xxxx` file   |
| COMMITTING | Received confirmation, committing locally | `sent.PID_xxxx` file   |
| IDLE       | Done, cleaned up                          | None                   |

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
|       |             | transaction complete, send  |             |                             |
|       |             | a confirmation e-mail to    |             |                             |
|       |             | the new alias               |             |                             |
+-------+-------------+-----------------------------+-------------+-----------------------------+
```

## Message Definitions

### Initiator to Responder

#### Transaction Request
```json
{
  "transaction_id": "a newly generated UUID",
  "type": "transaction",
  "expected_hash": "sha256-of-normalized-current-file",
  "new_file_content": "complete new alias file content"
}
```

I don't think the transaction ID is strictly required, but I expect
could be useful in debugging.

We also need to PID on the client side for error recovery, but the
server side doesn't care about this at all, so we store the PID in the
name name of the sent file, for example `sent.PID_75790`.

### Responder to Initiator

#### Committed
```json
{
  "transaction_id": "the UUID from the transaction being acknowledged"
  "type": "committed"
}
```

#### Already Done
```json
{
  "transaction_id": "the UUID from the transaction being acknowledged"
  "type": "already_done"
}
```

#### Error
```json
{
  "transaction_id": "the UUID from the transaction generating the error"
  "type": "error",
  "code": "busy|invalid|hash_mismatch|internal",
  "message": "Human-readable description"
}
```

## Collision Handling

When there is a current client request in process (staged or sent
files exist and the PID is not stale):

 - If the server receives an incoming TCP connection reply with
   "please try again later".
 - If a new client program is launched with a new request reply with
   "please try again later". 

| A's state                | New request on A's client | New TCP from B to A            |
|--------------------------|---------------------------|--------------------------------|
| server IDLE, client IDLE | accept                    | accept                         |
| server or client busy    | reject "try again"        | reject (A is busy) "try again" |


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

### Key Insight: Idempotent Recovery

Because B's handling is idempotent, recovery is conceptually simple:
**If sent file exists, resend it.**

B will respond:
- `committed` if it needed to apply the change
- `already_done` if it already has the change
- `hash_mismatch` if something else changed (needs manual intervention)

Either `committed` or `already_done` means A should commit locally.

### Failure Scenarios

| Failure Point                | A's Disk State | B's State       | Recovery                      |
|------------------------------|----------------|-----------------|-------------------------------|
| Before SENT                  | staged file    | unchanged       | User must retry               |
| After SENT, B didn't receive | sent file      | unchanged       | Resend, B applies normally    |
| After SENT, B committed      | sent file      | has new content | Resend, B says `already_done` |
| After A received response    | sent file      | has new content | A commits locally             |

### Communication Error (code still running)

If the transaction fails due to a communication error (timeout,
connection dropped, etc.), the code is still running and we can do
something about it.

If we are early in the transaction (no sent file saved) return an
error to the user (either via a reply e-mail or CLI message),
suggesting retrying.

If we have already saved a sent file, wait a few seconds, then
relaunch a new client transaction with a null request. Let the new
instance retry.

Note: I think `stderr` text returned to Postfix gets put in a reply
e-mail. But the details here need to be confirmed.

### Crash Recovery (code not running)

If the client crashes mid-transaction, a sent file may be left on disk.
This must be resolved before or during the next transaction attempt.

#### Recovery Mechanism

This code runs in two modes. A server, which is always running as a
daemon, and a client, which runs when request by some user.

In the case of a client that has died, we need a new client instance
to retry the transaction. The deamon watches for files appearing in
that directory and when it sees a sent file appear it watches for it
to either disappear (because the transaction completed) or become
stale if the client crashes, in that case it launches the new client
instance when it sees an orphan sent file.

Note the normal case is for a sent file to appear and then disappear
within a few seconds. For the normal case the daemon should do as
little as possible:

 - Be notified of a new sent file, 
 - set some sort of mechanism to be alerted in a few seconds (start
   out twice as long as a typical successful transaction),
 - be notified that the sent file has gone away so cancel the
   previous timed alert mechanism, and we are
   
…done.

Only in the case where the time is up do we do more:

 - Check if a process with that PID is still running, if so presume it
   is wedged, and kill it.,
 - Start a new client process with a null transaction request.

When the client is launched it first checks for a stale staged file.
If found, it deletes it (logging a warning) since the transaction never
reached the remote server and there is no consistency concern.

Then it checks for an old sent file. If there is one it does an atomic
rename with its current PID, and reattempts that transaction before
attempting any new request.

If the client crashes during the retry the new request fails badly to
be interpreted as a retry, and never appears to have even been
attempted.

Question: What if the other server went away? (Power failures can be
long.) Spinning in to tight-ish a retry loop seems a bad idea, if
nothing else we should be logging this and if we retry too frequently
it will fill logfiles with clutter. Let's have the daemon watch the
age of the creation (`birth`) timestamp of the sent file. If it gets
too old start to back off on the retry rate. (That timer mechanism
starts to get longer.) Lets decay out to a maximum of every 5-minutes.

## Batching (Future)

For CLI operations:
- Multiple operations staged locally
- Single "commit" sends complete file + expected hash
- Remote applies all or rejects all
- Reduces latency for multi-edit sessions

Email-triggered operations don't batch - each email is one `add`.

## File Formats

### Staged File (`staged.PID_xxxx`)

```json
{
  "created": "2025-01-15T10:30:00Z",
  "expected_hash": "sha256-of-current-normalized-file",
  "new_file_content": "complete new alias file content"
}
```

### Sent File (`sent.PID_xxxx`)

Same format as staged file. Presence indicates transaction in flight.

## Timing Parameters

| Parameter            | Default    | Description                 |
|----------------------|------------|-----------------------------|
| `connect_timeout`    | 30 seconds | TCP connection timeout      |
| `request_timeout`    | 60 seconds | Full transaction timeout    |

## Security Considerations

- **Authentication**: mTLS ensures both servers verify each other's identity
- **Encryption**: TLS 1.3 protects all traffic
- **Authorization**: Only the peer server can connect (certificate pinning)
- **No secrets in transit**: Alias data is not sensitive, but integrity matters

## Open Questions

- Admin notification mechanism (email? log? both?)
- CLI interface design

## Revision History

| Date       | Version | Description                                                                                          |
|------------|---------|------------------------------------------------------------------------------------------------------|
| 2026-01-15 | 0.1     | Initial draft                                                                                        |
| 2026-02-02 | 0.2     | Added detailed interlocking state tables, failure recovery paths, collision handling                 |
| 2026-02-02 | 0.3     | Merged specs, incorporated corrections: whole-file sync (not verbs), Postfix query for alias sources |
| 2026-02-02 | 0.4     | Simplified: idempotent B handling, removed last_commit/unacked tracking, recovery is just resend     |
| 2026-02-02 | 0.5     | Removed watchdog; retry and crash recovery now TBD                                                   |
| 2026-02-03 | 0.6     | Added transaction UUIDs for debugging and fleshed out error and edge case handling.                  |
| 2026-02-03 | 0.7     | Consistent staged.PID_xxxx naming; added stale staged file handling on client startup.               |
| 2026-02-03 | 0.8     | Fixed JSON syntax and table formatting, and clarified collision handling with stale PID conditions.  |
| 2026-02-03 | 0.9     | Updated file path to `/var/lib/alias_sync/auto_aliases`; added normalization rules summary.          |
