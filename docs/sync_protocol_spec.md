# Alias Sync Protocol Specification

## Overview

This document specifies the synchronization protocol for managing email aliases across two geographically separated mail servers. The protocol ensures eventual consistency while handling network failures, server crashes, and concurrent requests.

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

| Phase | A State | A Details | B State | B Details |
|-------|---------|-----------|---------|-----------|
| 1 | IDLE | No pending work | IDLE | No pending work |
| 2 | STAGED | Staged file on disk with full transaction data | IDLE | Unchanged |
| 3 | CONNECTING | Opening TCP socket to B | IDLE | Unchanged |
| 4 | CONNECTED | TCP established | CONNECTED | Accepts connection, sends `last_commit` message |
| 5 | RESOLVING | Checks B's `last_commit`, resolves any prior incomplete transaction (see Recovery section) | CONNECTED | Waiting |
| 6 | SENDING | Moves staged file to sent file, transmits transaction | CONNECTED | Waiting |
| 7 | WAITING | Awaiting response | PROCESSING | Validates request, stages changes |
| 8 | WAITING | Awaiting response | COMMITTED | Commits to disk, sends `committed` message, sets `unacked` flag |
| 9 | CONFIRMING | Received confirmation, committing locally | COMMITTED | Connection still open |
| 10 | CLEANUP | Deletes sent file, closes TCP | UNACKED | Connection closed, `unacked` flag remains |
| 11 | IDLE | Transaction complete | UNACKED | Awaiting A's next connection to acknowledge |
| 12 | (next connection) | Connects, receives `last_commit`, already has it | IDLE | Clears `unacked` flag (implicit acknowledgment) |

## Message Definitions

### Initiator to Responder

#### Transaction Request
```json
{
  "type": "transaction",
  "id": "uuid-v4",
  "action": "create_alias",
  "alias": "newalias@example.com",
  "target": "user@example.com",
  "metadata": {
    "created": "2025-01-15T10:30:00Z",
    "description": "Optional description"
  }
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
  "id": "uuid-v4-or-null",
  "action": "create_alias",
  "alias": "previousalias@example.com",
  "target": "otheruser@example.com"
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
  "code": "busy|invalid|internal",
  "message": "Human-readable description"
}
```

## Collision Handling

When a server has a pending transaction (staged or sent file exists) and receives either:
- A new local alias request, or
- An incoming TCP connection from the other server

It rejects with a "busy" error. The human requestor receives a "please try again later" message.

| Condition | Action |
|-----------|--------|
| New local request while STAGED, CONNECTING, SENDING, WAITING, or CONFIRMING | Reject: "busy, try again" |
| New local request while RESOLVING prior transaction | Reject: "busy, try again" |
| Incoming TCP while staged or sent file exists | Reject: "busy, try again" |
| Incoming TCP while UNACKED flag set | Reject: "busy, try again" |

This approach:
- Avoids deadlock (no retry loops, no priority negotiation)
- Uses human-initiated retry as natural randomization
- Keeps state machine simple

## Failure Recovery

### Failure Scenarios

| Failure Point | A's Disk State | B's Disk State | Resolution |
|---------------|----------------|----------------|------------|
| Before phase 6 (SENDING) | `staged` file | Nothing | A restarts, user must retry |
| Phase 6-7 (A sent, B processing) | `sent` file | Nothing | A's watchdog triggers recovery, A resends |
| Phase 8 (B committed, sending response) | `sent` file | Committed + `unacked` | A's watchdog triggers recovery, A commits |
| Phase 9 (A confirming) | `sent` file | Committed + `unacked` | A's watchdog triggers recovery, A commits |
| Phase 10-11 (A done, B unacked) | Nothing | `unacked` flag | Normal next connection clears it |

### Recovery Protocol (A's Watchdog)

The watchdog runs on the initiator side and periodically checks for stale state:

```
every 1 minute:
    if sent_file exists
       AND sent_file.age > 5 minutes
       AND no sync client process running:

        invoke sync client with --recovery flag
```

Recovery connection flow:

| Phase | A Action | B Action |
|-------|----------|----------|
| R1 | Connect to B | Accept, send `last_commit` |
| R2 | Compare `last_commit.id` with sent file | Wait |
| R3a | If match: commit locally, delete sent file | Already committed |
| R3b | If no match: resend transaction from sent file | Process and commit |
| R4 | Close connection | Clear `unacked` if applicable |

### B's Watchdog (Optional)

B cannot resolve `unacked` state without A connecting. B's watchdog can only:
- Log a warning if `unacked` flag is stale (e.g., > 1 hour)
- Alert an operator
- NOT automatically resolve (A must initiate)

## File Formats

### Staged File (`/var/lib/alias-sync/staged`)

```json
{
  "id": "uuid-v4",
  "created": "2025-01-15T10:30:00Z",
  "action": "create_alias",
  "alias": "newalias@example.com",
  "target": "user@example.com",
  "metadata": {
    "description": "Optional"
  }
}
```

### Sent File (`/var/lib/alias-sync/sent`)

Same format as staged file. Presence indicates transaction in flight.

### Unacked Flag (`/var/lib/alias-sync/unacked`)

```json
{
  "id": "uuid-v4",
  "committed_at": "2025-01-15T10:30:05Z",
  "action": "create_alias",
  "alias": "newalias@example.com",
  "target": "user@example.com"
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

## Future Extensions

- **Batch transactions**: Multiple alias operations in one connection
- **Conflict resolution**: Handle same alias created on both servers simultaneously
- **Audit log**: Record all transactions for debugging/compliance
- **Health endpoint**: Simple status check without full transaction

## Revision History

| Date | Version | Description |
|------|---------|-------------|
| 2025-01-15 | 0.1 | Initial draft from design discussion |
