# Alias Sync Application

## Purpose

How the generic sync and communications protocols are used to
synchronize e-mail aliases between two symmetric Postfix mail servers.

This document covers the application-specific logic that sits
above the two generic layers. It is not a protocol spec; it is
guidance for implementation.


## Architecture

```
+--------------------------------------------------+
|  Application Layer (this document)               |
|  Alias parsing, normalization, conflict checks,  |
|  postalias, confirmation e-mail, entry points    |
+--------------------------------------------------+
|  Sync Protocol (sync.md)                         |
|  Exclusive lock, fingerprint verification,       |
|  two-phase commit, crash recovery                |
+--------------------------------------------------+
|  Communications Protocol (communications.md)     |
|  mTLS, message framing --                        |
|  generic secure point-to-point messaging         |
+--------------------------------------------------+
```


## Design Invariants

Two principles govern every entry point:

1. **Quick feedback**: The user hears back within seconds — a
   confirmation that the alias was created, or an error explaining
   why not. The program never silently queues work for later.

2. **Both-or-neither**: An alias is committed on both servers or on
   neither. If the peer is unreachable after a few quick retries,
   nothing is written locally and the user receives an error. The
   one exception is a mid-protocol network failure (connection drops
   after local write, before the peer confirms); the transaction
   file mechanism handles eventual recovery for this rare case.

These apply to the pipe path (feedback via e-mail) and the CLI
path (feedback on the terminal).


## Verbs

Initial implementation: `add` only, add a new alias to alias files on
both e-mail servers.

Future verbs (these don't change the sync protocol, which always
sends complete file content):
- `delete(alias)` -- remove an entry
- `modify-destination(alias, new_destination)` -- change RHS
- `modify-alias(old_alias, new_alias)` -- change LHS
- `modify-comment(alias, new_description)` -- change metadata



## Entry Points

### E-mail-triggered

1. User sends a specially formatted e-mail to the alias-creation
   address
2. Postfix routes it to a pipe transport
3. Our program is invoked with the e-mail on stdin and the
   recipient address as a command-line argument
4. Program authenticates the sender (SASL, via Postfix-provided
   environment)
5. Program parses the e-mail to extract: alias name, source domain,
   destination, description
6. Program checks for conflicts in external alias files (see
   Conflict Detection)
7. Program attempts sync (which includes a conflict check against
   the managed file under the lock). If the peer is unreachable,
   retries up to `SYNC_CONNECT_ATTEMPTS` (3) times at
   `SYNC_RETRY_DELAY` (2-second) intervals.
8. On success (both servers committed): send confirmation e-mail
   to the new alias at the source domain
9. On failure:
   - Peer unreachable after retries: send an error e-mail to the
     sender via sendmail explaining the situation, exit 0 so
     Postfix does not also bounce or defer. Nothing was written
     locally.
   - Conflict, bad format, or auth failure: exit with the
     appropriate sysexits code (see cli.md). Postfix bounces with
     the program's stderr diagnostic.


### CLI

1. Admin runs a command on either server
2. Program checks for conflicts in external alias files
3. Program attempts sync (which includes a conflict check against
   the managed file under the lock). If the peer is unreachable,
   retries up to `SYNC_CONNECT_ATTEMPTS` (3) times at
   `SYNC_RETRY_DELAY` (2-second) intervals.
4. On success: report to terminal
5. On failure: print error to stderr, exit 1


### Inbound, E-mail Triggered (server role)

Handled automatically. The daemon listens via the communications
transport. When the peer connects, the sync protocol's responder
logic runs (acquiring the lock, checking fingerprints), and the
storage callbacks handle alias-file-specific work.


### Inbound, CLI Triggered (server role)

The daemon's inbound handler deserializes the `type` field from
incoming messages and dispatches:

- `"sync_request"` -> sync handler (existing logic)
- `"status_request"` -> status handler: reads the alias file,
  computes fingerprint, counts entries, returns a
  `status_response`

The status handler is read-only and does not acquire the sync
lock.


## Storage Implementation

The sync protocol requires three operations for alias sync: `read()`,
`fingerprint(data)`, and `write(data)`.


### read()

1. Read the alias file from `ALIAS_FILE_PATH`
2. Normalize it (see alias-file-format.md for rules):
   - Alias lines: RHS targets grouped by type, alphabetized
     within groups, minimal whitespace
   - Metadata comments: preserved as-is
   - Other content: preserved verbatim
3. Return the normalized content

Normalization ensures that both peers produce the same
fingerprint for logically identical files.


### fingerprint(data)

Compute a SHA-256 hash of the data. Return it as a hex string.

Both peers must use the same algorithm. SHA-256 is sufficient
for detecting divergence (this is not a security application
of hashing; it's a consistency check).


### write(data)

1. Write the data to `ALIAS_FILE_PATH` (atomically: write to
   temp file, rename into place)
2. Run `postalias` to rebuild the Postfix alias database

Both steps must succeed. If `postalias` fails, this is an error, the
write should be rolled back (restore the previous file).


## Wire Format

The sync protocol defines abstract request and response types.
For our implementation, they are serialized as JSON for the
communications transport.


### Sync Request

```json
{
  "type": "sync_request",
  "timestamp": "ISO 8601 with time and zone",
  "transaction_id": "randomly generated UUID",
  "expected_fingerprint": "SHA-256 hex string",
  "new_content": "complete new alias file content"
}
```

The `transaction_id` is not used by the sync protocol itself.
It is added by the application for debugging and log correlation.


### Sync Responses

All sync responses include `"type": "sync_response"` for dispatch
and a `"result"` field indicating the outcome.

**Committed:**
```json
{"type": "sync_response", "transaction_id": "UUID", "result": "committed"}
```

**Already done:**
```json
{"type": "sync_response", "transaction_id": "UUID", "result": "already_done"}
```

**Busy:**
```json
{"type": "sync_response", "transaction_id": "UUID", "result": "busy"}
```

**Mismatch:**
```json
{
  "type": "sync_response",
  "transaction_id": "UUID",
  "result": "mismatch",
  "message": "Human-readable description"
}
```

This is caused by mismatch between the aliases on the two systems,
probably because some file was edited by hand and is inconsistent
between the two.


**Error:**
```json
{
  "type": "sync_response",
  "transaction_id": "UUID",
  "result": "error",
  "message": "Human-readable description"
}
```

This is caused by some other error. It could be a full disk or a
permissions problem, or it could be a bug in the program.


### Status Request

Sent by the `status` subcommand to the peer's daemon.

```json
{"type": "status_request"}
```

No other fields. The peer identifies the caller via the mTLS
certificate.


### Status Response

```json
{
  "type": "status_response",
  "fingerprint": "SHA-256 hex string",
  "alias_count": 14
}
```

The caller compares the peer's `fingerprint` to its own locally
computed fingerprint to determine consistency.



## Transaction Files

The sync protocol requires that transactions be persisted to disk for
crash recovery. The format is the same as the "Sync Request" format.


Files are named `staged.PID_xxxxx` or `sent.PID_xxxxx`, where
the PID identifies the owning process. The filesystem's
modification time is used for staleness checks (no timestamp
field needed in the file).


## Prepare Callback

The sync protocol's initiator calls the application to prepare
new content, under the exclusive lock. For an `add` operation:

1. Parse the current alias file
2. Verify the new alias doesn't already exist in the managed file
   (Stage 2 of Conflict Detection)
3. Add the new entry (alias line + metadata comment)
4. Normalize the result
5. Return the new content

This runs between acquiring the lock and sending the request,
so the file cannot change between reading and sending.


## Conflict Detection

Before accepting an `add`, the alias is checked in two stages:

**Stage 1 — external files (before the sync lock):**

Query `postconf alias_maps`, parse the result, and check each
listed file (other than the managed file) for the alias name. This
catches conflicts in `/etc/aliases` or other Postfix alias sources.
If found, reject immediately with details about which file contains
the conflict.

This runs before acquiring the sync lock because it involves
external I/O (reading other files, running postconf) and the lock
should be held briefly.

**Stage 2 — managed file (inside the prepare callback, under the
lock):**

Check the current managed alias file for a duplicate. This runs
under the sync protocol's exclusive lock, so the file cannot
change between reading and checking. If found, reject with the
creation date and description from the metadata comment.

The two-stage approach catches the common case (conflict in an
external file) without holding the lock, and catches the race
condition (alias added between stage 1 and lock acquisition)
under the lock.

Neither `postalias` nor Postfix itself detects cross-file
collisions; Postfix silently uses the first match in `alias_maps`
order. Our own check is the only defense.

**Error reporting:**

A conflict is a permanent error. For the pipe path: exit
`EX_DATAERR` (65); Postfix bounces the message and includes the
program's stderr diagnostic. For the CLI path: print the conflict
details to stderr, exit 1.


## Post-Commit Actions

After a successful sync (both peers have the new content):

- **Confirmation e-mail**: sent to the new alias address, "at" the
  originating server's domain. Confirms the alias is working.
- **postalias**: already handled by `storage.write()` on both
  peers.


## Admin Notification

The administrator is notified for errors that cannot be resolved
automatically:

- **Mismatch**: the peers' files have diverged; manual
  resolution required
- Persistent sync failures (peer unreachable for extended period)
- `postalias` failure

For e-mail-triggered requests, notification is via e-mail to the
administrator. For CLI usage, errors go directly to the terminal.


## Daemon Architecture

The daemon subcommand runs four concurrent activities.

**Main thread**: Performs startup, spawns the other three threads,
then waits for a shutdown signal. On receiving a signal, sets the
shared shutdown flag and joins all threads before exiting.

**Listener thread**: Runs a TLS accept loop on the configured
port. For each inbound connection, deserializes the message type
and dispatches:

- `sync_request` → sync protocol responder (acquires lock,
  verifies fingerprint, writes if matched)
- `status_request` → status handler (reads alias file, computes
  fingerprint, returns count; does not acquire the sync lock)

Connections are handled one at a time. The sync lock prevents
concurrent modifications, and typical transactions complete in
milliseconds.

**Recovery thread**: Monitors for orphaned transaction files
(`sent.*`) indicating crashed or interrupted sync operations:

1. Orphan detected (sent file exists, owning PID is dead): acquire
   the sync lock, retry the transaction from the sent file.
2. Retry succeeds: delete the transaction file, reset the retry
   interval.
3. Retry fails (peer unreachable): set a retry timer starting at
   `INITIAL_RETRY_INTERVAL` (20 seconds), doubling on each failure,
   capped at `MAX_RETRY_INTERVAL` (5 minutes).
4. File disappears for any reason: cancel the timer, reset the
   interval.

Retry state is in-memory. On daemon restart, orphaned files are
discovered fresh and retried starting with the initial interval.
The transaction file's continued existence is the durable record
of intent; the timer only controls pacing.

The daemon performs recovery itself rather than spawning a client
process. It already has the transport and initiator code, and
inline recovery is self-correcting: if recovery fails, the
transaction file remains and the daemon retries. A spawned child
would add failure modes (child crashes, needs its own recovery)
without benefit.

Recovery runs in a dedicated thread so a panic cannot bring down
the daemon.

**Cert-watch thread**: Polls the three certificate files
(`server.key`, `server.crt`, `peer.crt`) by `stat()`ing and
comparing modification times. The poll interval depends on state:

| Constant                        | Value      | When                              |
|---------------------------------|------------|-----------------------------------|
| `CERT_POLL_INTERVAL_DEGRADED`   | 5 seconds  | `peer.crt` is missing             |
| `CERT_POLL_INTERVAL_HEALTHY`    | 30 seconds | Fully operational                 |

On change, reloads and validates certificates, then swaps the TLS
configuration via the shared `Arc<RwLock<TlsState>>`. See
mtls-certificates.md for the full reload rules.


### Startup Sequence

1. Load configuration
2. Initialize logging (syslog, mail facility)
3. Write PID file
4. Load certificates, build initial TLS configuration (or enter
   degraded mode)
5. Start cert-watch thread
6. Start recovery thread
7. Start listener thread
8. Wait for shutdown signal


### Signal Handling

**SIGTERM / SIGINT**: Trigger graceful shutdown:

1. Main thread sets the shared shutdown flag (`AtomicBool`)
2. Listener thread stops accepting new connections; finishes any
   in-flight request
3. Recovery thread cancels any pending retry timer
4. Cert-watch thread exits at its next poll interval
5. Main thread joins all three threads and exits

**SIGHUP**: Not used. Certificate reloading is handled by file
polling; the configuration file is read once at startup and does
not change at runtime.


### Relationship to CLI Processes

The `pipe` and `new-alias` subcommands are separate short-lived
processes, not threads within the daemon. They act as sync
initiators: they modify the local alias file and connect outbound
to the remote peer's daemon. The local daemon is not involved in
locally initiated sync operations.

Coordination between CLI processes and the daemon is through the
filesystem: the sync lock file prevents concurrent modifications,
and transaction files enable crash recovery by the daemon's
recovery thread.


## Code Examples

Rust-like pseudocode showing how the application layer connects
to the generic sync module. The sync module defines a storage
trait; the application implements it for alias files. The sync
engine then handles the protocol while the application provides
a prepare callback and triggers the process.

### The storage trait (defined by sync module, generic)

```rust
trait SyncStorage {
    fn read(&self) -> Result<Vec<u8>>;
    fn fingerprint(&self, data: &[u8]) -> String;
    fn write(&self, data: &[u8]) -> Result<()>;
}
```

### Application's implementation

```rust
impl SyncStorage for AliasStorage {
    fn read(&self) -> Result<Vec<u8>> {
        let raw = fs::read_to_string(&self.alias_path)?;
        let normalized = normalize_alias_file(&raw);
        Ok(normalized.into_bytes())
    }

    fn fingerprint(&self, data: &[u8]) -> String {
        sha256_hex(data)
    }

    fn write(&self, data: &[u8]) -> Result<()> {
        atomic_write(&self.alias_path, data)?;
        run_postalias()
    }
}
```

### Application entry point

```rust
fn handle_alias_request(
    sync: &SyncEngine,
    email: &ParsedEmail,
) -> Result<()> {
    let alias = extract_alias_request(email)?;
    check_postfix_conflicts(&alias)?;

    sync.initiate(|current_data| {
        let mut file = parse_alias_file(current_data)?;
        file.add(&alias.name, &alias.dest, &alias.desc)?;
        Ok(file.normalize())
    })?;

    send_confirmation(&alias)?;
    Ok(())
}
```

The sync engine holds references to the transport and storage.
The closure receives the current data (already canonical, read
under the lock) and returns the new content.

### Inbound handler (called by transport automatically)

```rust
// Registered once at startup:
sync.listen();  // installs the responder as the transport handler

// Under the hood, the sync module's responder does:
//   current = storage.read()
//   current_fp = storage.fingerprint(current)
//   new_fp = storage.fingerprint(request.new_content)
//   ... compare and respond ...
```

The application's storage callbacks (`read`, `fingerprint`,
`write`) handle all alias-specific work. The sync module
orchestrates the protocol without knowing what the data is.


## Future: Batching

For CLI operations, multiple changes may be staged locally and
committed as a single transaction. The sync protocol is
unchanged -- it always sends the complete data. The application
layer stages the edits and produces one final blob for sync.
