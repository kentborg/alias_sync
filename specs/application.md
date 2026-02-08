# Alias Sync Application

## Purpose

How the generic sync and communications protocols are used to
synchronize email aliases between two Postfix mail servers.

This document covers the application-specific logic that sits
above the two generic layers. It is not a protocol spec; it is
guidance for implementation.

## Architecture

```
+--------------------------------------------------+
|  Application Layer (this document)               |
|  Alias parsing, normalization, conflict checks,  |
|  newaliases, confirmation email, entry points    |
+--------------------------------------------------+
|  Sync Protocol (sync.md)                         |
|  Hash verification, two-phase commit, crash      |
|  recovery -- generic blob synchronization        |
+--------------------------------------------------+
|  Communications Protocol (communications.md)     |
|  mTLS, message framing, exclusive lock --        |
|  generic secure point-to-point messaging         |
+--------------------------------------------------+
```

## Entry Points

### Email-triggered (initial implementation)

1. User sends a specially formatted email to the alias-creation
   address
2. Postfix routes it to a pipe transport
3. Our program is invoked with the email on stdin and the
   recipient address as a command-line argument
4. Program authenticates the sender (SASL, via Postfix-provided
   environment)
5. Program parses the email to extract: alias name, destination,
   description
6. Program checks for conflicts (see below)
7. Program calls the sync protocol with a prepare callback that
   adds the alias to the current file
8. On success: send confirmation email to the new alias
9. On failure: report error (stderr back to Postfix, which
   generates a bounce or notification)

### CLI (future)

1. Admin runs a command on either server
2. Program checks for conflicts
3. Program calls the sync protocol
4. Results reported to the terminal

### Inbound sync (server role)

Handled automatically. The daemon listens via the communications
transport. When the peer connects, the transport acquires the
exclusive lock, the sync protocol's responder logic runs, and
the storage callbacks handle alias-file-specific work.

## Storage Implementation

The sync protocol requires `read_current()` and `write(data)`.
For alias sync:

### read_current()

1. Read the alias file from `ALIAS_FILE_PATH`
2. Normalize it (see alias-file-format.md for rules):
   - Alias lines: RHS targets grouped by type, alphabetized
     within groups, minimal whitespace
   - Metadata comments: preserved as-is
   - Other content: preserved verbatim
3. Return the normalized content

Normalization ensures that both peers produce the same hash for
logically identical files. This is critical -- the sync protocol
relies on deterministic hashing.

### write(data)

1. Write the data to `ALIAS_FILE_PATH` (atomically: write to
   temp file, rename into place)
2. Run `newaliases` to rebuild the Postfix alias database

Both steps must succeed. If `newaliases` fails, the write should
be rolled back (restore the previous file).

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
than `ALIAS_FILE_PATH`.

## Verbs

Initial implementation: `add` only.

Future verbs (these don't change the sync protocol, which always
sends complete file content):
- `delete(alias)` -- remove an entry
- `modify-destination(alias, new_destination)` -- change RHS
- `modify-alias(old_alias, new_alias)` -- change LHS
- `modify-comment(alias, new_description)` -- change metadata

## Post-Commit Actions

After a successful sync (both peers have the new content):

- **Confirmation email**: sent to the new alias address, on the
  originating server's domain. Confirms the alias is working.
- **newaliases**: already handled by `storage.write()` on both
  peers.

## Admin Notification

The administrator is notified for errors that cannot be resolved
automatically:

- `hash_mismatch`: the peers' files have diverged; manual
  resolution required
- Persistent sync failures (peer unreachable for extended period)
- `newaliases` failure

For email-triggered requests, notification is via email to the
administrator. For CLI usage, errors go directly to the terminal.

## Daemon Monitoring

The daemon watches the transaction file directory for crash
recovery:

1. New sent file appears -> start a timer (~2x typical
   transaction time)
2. Sent file disappears within timer -> done, cancel timer
3. Timer fires, PID alive -> process is wedged, kill it
4. Timer fires, PID dead -> orphan detected
5. Acquire transport lock, retry the transaction from the sent
   file
6. If peer unreachable, back off retry interval (max 5 minutes)

The normal case (sent file appears and disappears within seconds)
should be lightweight -- just a timer set and cancelled.

## Future: Batching

For CLI operations, multiple changes may be staged locally and
committed as a single transaction. The sync protocol is
unchanged -- it always sends the complete data. The application
layer stages the edits and produces one final blob for sync.
