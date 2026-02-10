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
6. Program checks for conflicts (see below)
7. Program calls the sync protocol with a prepare callback that
   adds the alias to the current file
8. On success: send confirmation e-mail to the new alias at the source
   domain
9. On failure: report error (stderr back to Postfix, which
   generates a bounce or notification)


### CLI

1. Admin runs a command on either server
2. Program checks for conflicts
3. Program calls the sync protocol
4. Results reported to the terminal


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
2. Verify the new alias doesn't conflict (see below)
3. Add the new entry (alias line + metadata comment)
4. Normalize the result
5. Return the new content

This runs between acquiring the lock and sending the request,
so the file cannot change between reading and sending.


## Conflict Detection

Before accepting an `add`, check that the alias doesn't already
exist in any source Postfix consults:

```
postconf alias_maps
```

Parse the result and check each listed file. If the alias exists,
reject with details:
- Which file contains it
- Creation date and description (if from our managed file)

This is a read-only check. The program never modifies files other
than `ALIAS_FILE_PATH`. Neither `postalias` nor Postfix itself
detects cross-file collisions; Postfix silently uses the first
match in `alias_maps` order. Our own check is the only defense.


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


## Daemon Monitoring

The daemon watches the transaction file directory (using `inotify`)
for crash recovery:

1. New sent file appears -> start a timer (~2x typical
   transaction time)
2. Sent file disappears within timer -> done, cancel timer
3. Timer fires, PID alive -> process is wedged, kill it
4. Timer fires, PID dead -> orphan detected
5. Acquire sync lock, retry the transaction from the sent file

The daemon performs recovery itself rather than spawning a client
process. It already has the transport and initiator code, and
inline recovery is self-correcting: if recovery fails, the
transaction file remains and the daemon retries. A spawned child
would add failure modes (child crashes, needs its own recovery)
without benefit.

Recovery runs in a dedicated thread so a panic cannot bring down
the daemon.

If recovery fails because the peer is unreachable, the daemon
sets a retry timer starting at the normal timeout interval and
doubling on each failure, capped at 5 minutes. A successful
recovery (or the file disappearing for any reason) cancels the
retry timer and resets the interval. The transaction file's
continued existence is the durable record of intent; the timer
only controls pacing.

The normal case (sent file appears and disappears within seconds)
is lightweight -- just a timer set and cancelled.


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
