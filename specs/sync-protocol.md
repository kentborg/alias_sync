# Sync Protocol Specification

## Overview

Both mail servers maintain identical alias files. Changes must be
applied to both servers atomically - if either fails, the operation
fails and the administrator is alerted.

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

Initial implementation supports `add` only. Protocol should
accommodate other verbs without redesign.

## Conflict Detection

Before accepting an `add` operation, check that the alias doesn't
already exist in any alias source:

- `/etc/postfix/auto_aliases` (the managed file)
- `/etc/aliases` (system aliases)
- Any other alias sources Postfix is configured to use

If conflict found, reject with details:
- Which file contains the existing alias
- Creation date and description (if from auto_aliases)

This is a read-only check. The program never modifies files other
than auto_aliases.

Postfix can be queried for its configured alias sources:

    postconf alias_maps

This returns the list of sources Postfix consults when delivering
mail, which can be parsed to determine which files to check for
conflicts.

## Sync Verification

To detect unexpected divergence between the two servers' auto_aliases
files:

1. Initiating server reads and normalizes its alias file
2. Computes SHA-256 hash of normalized content
3. Applies the change locally, producing new file content
4. Sends to remote: expected hash + new file content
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

## Batching (Future)

For CLI operations:
- Multiple operations staged locally
- Single "commit" sends batch + expected hash
- Remote applies all or rejects all
- Reduces latency for multi-edit sessions

Email-triggered operations don't batch - each email is one `add`.

## Failure Handling

If sync fails:
- Local change is not applied
- Administrator is notified (mechanism TBD)
- State remains consistent (both servers unchanged)

## Transport (TBD)

How servers communicate is not yet specified. Likely:
- TLS connection with certificate-based authentication
- Request/response model
- Details deferred to implementation phase

## Open Questions

- Exact normalization rules
- Admin notification mechanism (email? log? both?)
- Transport protocol details
- CLI interface design
