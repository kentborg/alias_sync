# Plan: Implement the alias-file Crate

## Context

The alias-file crate is the first library crate to implement per
`docs/implementation-order.md`. It provides pure data manipulation for
the alias file format: parsing, serialization (with normalization),
alias name validation, and SHA-256 fingerprinting. No I/O -- the binary
crate's application module handles file reads/writes and wires these
functions into the SyncStorage trait.

The crate is currently a stub (doc comment only in lib.rs, no
dependencies in Cargo.toml).

## Dependencies to Add

**Workspace `Cargo.toml` `[workspace.dependencies]`:**
```toml
chrono = { version = "0.4", default-features = false }
sha2 = "0.10"
```

**`crates/alias-file/Cargo.toml` `[dependencies]`:**
```toml
thiserror = { workspace = true }
chrono = { workspace = true }
sha2 = { workspace = true }
```

No anyhow (parse never fails, other APIs use specific error types).
No serde (file format is custom text, not structured serialization).

## Module Structure

```
crates/alias-file/src/
  lib.rs          -- module declarations, re-exports, public API surface
  error.rs        -- ParseWarning enum, AliasNameError struct (thiserror)
  types.rs        -- AliasFile, FileEntry, AliasEntry, constants
  validate.rs     -- RFC 5321 dot-string alias name validation
  parse.rs        -- text -> (AliasFile, Vec<ParseWarning>)
  normalize.rs    -- RHS target classification/sorting (pub(crate))
  serialize.rs    -- AliasFile -> normalized String (impl on AliasFile)
  fingerprint.rs  -- SHA-256 hex digest
```

## Types (types.rs)

```
const MAX_DESCRIPTION_CHARS: usize = 5_000;
const METADATA_SEPARATOR: &str = " \u{2014} ";  // space-em-dash-space

struct AliasFile { header: String, entries: Vec<FileEntry> }
enum FileEntry { Conforming(AliasEntry), LegacyAlias{..}, Other(String) }
struct AliasEntry { date, description, alias, targets, extra_fields }
```

All derive `Debug, Clone, PartialEq, Eq` (needed for round-trip test
assertions).

Methods on AliasFile:
- `new_with_header(pkg_name: &str)` -- takes pkg_name as param (not
  `env!` since this is a library crate)
- `add_entry(entry: AliasEntry)` -- append
- `contains_alias(name: &str) -> bool` -- case-insensitive, checks
  BOTH Conforming and LegacyAlias entries (Other entries have no
  alias name and are never matched)
- `find_entry(name: &str) -> Option<&FileEntry>` -- returns the
  FileEntry variant (Conforming or LegacyAlias) holding that alias
  name, case-insensitive. Callers pattern-match to get metadata
  (Conforming) or just name+targets (LegacyAlias). Needed for
  conflict reporting: "already exists, created DATE with DESC".
- `alias_count() -> usize` -- conforming + legacy count

## Validation (validate.rs)

`validate_alias_name(name: &str) -> Result<String, AliasNameError>`

RFC 5321 dot-string: one or more atoms separated by dots. Each atom:
letters, digits, `!#$%&'*+-/=?^_`{|}~`. Returns lowercased name on
success.

## Parsing (parse.rs)

`parse(input: &str) -> (AliasFile, Vec<ParseWarning>)`

Line-by-line state machine with peekable iterator:
- Collect header lines until first metadata comment or alias line
- Metadata comment: `# YYYY-MM-DD \u{2014} description`
- If metadata followed by alias line + blank: Conforming entry
- Alias line without metadata: LegacyAlias
- Orphaned metadata (not followed by alias): warning + Other
- Invalid date in metadata: warning, alias becomes LegacyAlias
- Description truncated at MAX_DESCRIPTION_CHARS with warning
- Extra fields (after second ` \u{2014} `) preserved

Parser does NOT call validate_alias_name -- it accepts any Postfix
alias syntax. Validation is for creating new aliases, not reading files.

## Normalization (normalize.rs, pub(crate))

Target classification:
- starts with `/` -> File
- starts with `|` -> Command
- starts with `:include:` -> Include
- else -> Address

`sort_targets(targets) -> Vec<String>`: sort by kind then alphabetical.
`format_alias_line(name, targets) -> String`: `"name: t1, t2"` format.

## Serialization (serialize.rs)

`impl AliasFile { fn serialize(&self) -> String }`

- Header verbatim
- Conforming: metadata comment + normalized alias line + blank line
- LegacyAlias: normalized alias line (raw field ignored) + blank line
- Other: verbatim
- Description em-dash escaping: ` \u{2014} ` -> ` - ` on write
- Extra fields appended after second separator

## Fingerprint (fingerprint.rs)

`fingerprint(data: &[u8]) -> String`: SHA-256 as lowercase hex via
`format!("{:x}", hasher.finalize())`. No `hex` crate needed.

## Implementation Order

1. error.rs -- no internal deps
2. types.rs -- depends on chrono
3. validate.rs -- depends on error.rs
4. fingerprint.rs -- depends on sha2 only
5. normalize.rs -- pure string manipulation
6. parse.rs -- depends on error.rs, types.rs
7. serialize.rs -- depends on types.rs, normalize.rs
8. lib.rs -- module declarations and re-exports
9. Tests in each module (built alongside, not after)

Steps 1-5 are independent of each other. Step 6 needs 1-2. Step 7
needs 2 and 5.

## Test Plan

Tests go in `#[cfg(test)] mod tests` within each module.

**validate.rs tests:**
- Valid names: `foo`, `foo-bar`, `kent.borg`, `a`, all RFC 5321 specials
- Invalid: empty, spaces, `@`, `"`, leading/trailing/consecutive dots, non-ASCII
- Returns lowercased name

**parse.rs tests (the most critical):**
- Empty input
- Header only
- Single/multiple conforming entries
- Legacy alias (no metadata)
- Mixed conforming + legacy + stray comments
- Orphaned metadata -> warning
- Invalid date -> warning + LegacyAlias fallback
- Extra fields preserved
- Description near/over 5k limit
- Multi-target aliases
- Whitespace variations

**serialize.rs tests (round-trip is THE critical property):**
- parse -> serialize -> parse produces identical AliasFile
- Conforming entry exact output format
- Legacy alias normalized (raw ignored)
- Other preserved verbatim
- Em-dash escaping on write
- Extra fields round-trip

**normalize.rs tests:**
- Target classification for each kind
- Sort order: addresses < files < commands < includes
- Within-kind alphabetical sorting
- format_alias_line output

**fingerprint.rs tests:**
- SHA-256 of empty bytes (known vector)
- SHA-256 of "hello" (known vector)
- Same content -> same fingerprint

**types.rs tests:**
- contains_alias case-insensitive
- contains_alias finds both Conforming and LegacyAlias entries
- contains_alias does not match Other entries
- find_entry returns Conforming variant when alias is conforming
- find_entry returns LegacyAlias variant when alias is legacy
- find_entry returns None for non-existent alias
- alias_count counts both Conforming and LegacyAlias
- add_entry appends at end

## Verification

After implementation:
```
just fmt
just lint      # zero clippy warnings
just test      # all tests pass
```

## Files Modified

- `/home/kentborg/programming/alias_sync_claude/Cargo.toml` -- add chrono, sha2 to workspace deps
- `/home/kentborg/programming/alias_sync_claude/crates/alias-file/Cargo.toml` -- add dependencies
- `/home/kentborg/programming/alias_sync_claude/crates/alias-file/src/lib.rs` -- replace stub
- New files in `crates/alias-file/src/`: error.rs, types.rs, validate.rs, parse.rs, normalize.rs, serialize.rs, fingerprint.rs
