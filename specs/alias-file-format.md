# Alias File Format Specification

## Location

Directory: something like `/var/lib/alias_sync/`, but in code refer to
this via `VAR_LIB_DIR`.

File: something like `auto_aliases` Full path: something like
`/var/lib/alias_sync/auto_aliases`, but in code refer to this via
`ALIAS_FILE_PATH`.

Same path on both servers.


## File Header

The file begins with an explanatory header:

```
# Auto-generated aliases managed by <PKG_NAME>
#
# New entries are added by sending specially formatted e-mail to
# makeaddress@<your-domain>. Each entry has a metadata comment
# (date and description) followed by the alias line.
# Format is particular - edit by hand only with care.
```


## Entry Ordering

New entries are appended at the end of the file. Entries are never
reordered. This is safe because the sync protocol sends the complete
file content — there is no concurrent appending by multiple writers.


## Entry Format

Each alias entry consists of three lines:
1. A metadata comment line
2. The Postfix alias line
3. A blank line (separating entries for readability)

### Example

```
# 2026-02-01 — Buying from abebooks.com
kentborg-abebooks: kentborg

# 2026-02-03 — Newsletter signup
kentborg-news-a1b2: kentborg

```

Note the trailing blank line, making the last entry also three lines.


## Metadata Comment Format

```
# YYYY-MM-DD — description
```

- **Date**: ISO 8601 format (`YYYY-MM-DD`), UTC
- **Separator**: space-em-dash-space (` — `, U+2014)
- **Description**: free text provided by user when creating the alias


### Escaping

If the user's description contains ` — ` (space-em-dash-space), it is
silently converted to ` - ` (space-hyphen-space) to avoid breaking the
format.


## Extensibility

Future fields may be added after a second ` — ` separator, though this
is reserved, for now, only date and description are used.


## Postfix Integration

This file is used in addition to any conventional aliases files, such
as `/etc/aliases`. Postfix must be configured to read from this file
(via `postalias` to build the database).


## Alias Name Validation

An alias name is valid if it is a legal unquoted local-part of an
e-mail address per RFC 5321 (a "dot-string"): one or more atoms
separated by dots, where each atom consists of letters, digits, and
the characters ``!#$%&'*+-/=?^_`{|}~``.

Additional constraints:

- **Case-insensitive**: Postfix lowercases alias lookups, so
  `Kent-Foo` and `kent-foo` are the same alias. Names are stored
  lowercase.
- **No quoted forms**: The quoted-string form (`"odd name"`) is
  legal per RFC but impractical as an e-mail alias. Rejected.
- **Non-empty**: The local-part must have at least one character.

Validation is applied when creating a new alias (both the e-mail
and CLI paths). Invalid names are rejected with an error before
the sync protocol is invoked.


## Conflict Detection

Before adding an alias, we check for conflicts in all alias files
Postfix is configured to use (via `postconf alias_maps`), including
our own file. If the alias already exists in any source, the
operation is rejected and an error is reported back to the requestor.

### External Alias Files

External alias files are read-only:

- Parse them to extract alias names for conflict detection
- Never modify them
- No need to normalize or preserve their formatting


## Normalization

Our file (likely `auto_aliases`, access via `ALIAS_FILE_PATH`) is fully
normalized on every write. This ensures both servers produce identical
output for hash comparison.

### Alias Line Rules

- **RHS ordering**: Group targets by type in this order (per
  aliases(5) man page), alphabetized within each group:
  1. Addresses (local usernames or e-mail addresses)
  2. Files (paths starting with `/`)
  3. Commands (starting with `|`)
  4. Includes (starting with `:include:`)
- **Whitespace**: Minimal - single space after colon, single space
  after each comma: `alias: target1, target2`
- **No trailing whitespace** on any line
- **Spaces only** - no tabs


### Metadata Line Rules

- Standard format: `# YYYY-MM-DD — description`
- Not whitespace-normalized (description is user content)


### Legacy Aliases

Alias lines without our metadata (`LegacyAlias` entries) are
normalized like any other alias line. Only the alias name and targets
are preserved; formatting is not.


### Other Content

Non-functional content (stray comments, extra blank lines) is
preserved verbatim. This should be rare since we control this file.


## In-Memory Representation

```rust
use chrono::NaiveDate;

/// The entire alias file
pub struct AliasFile {
    /// Header block (preserved verbatim, includes trailing newlines)
    pub header: String,
    /// Entries in file order
    pub entries: Vec<FileEntry>,
}

/// A file entry: conforming, legacy alias, or other content
pub enum FileEntry {
    /// A well-formed entry (metadata + alias + blank line)
    Conforming(AliasEntry),
    /// Alias line without our metadata (legacy/hand-added)
    LegacyAlias {
        alias: String,
        targets: Vec<String>,
        /// Original line (for external files; normalized on write for our file)
        raw: String,
    },
    /// Non-alias content (comment lines, white space lines, unknown)
    Other(String),
}

/// A conforming alias entry
pub struct AliasEntry {
    pub date: NaiveDate,
    pub description: String,
    pub alias: String,
    /// Right-hand side - usually one target, but can be multiple
    pub targets: Vec<String>,
    /// Reserved for future fields (content after second ` — `)
    pub extra_fields: Option<String>,
}
```


## Parsing Notes

- Comment line always immediately precedes its alias line
- Blank lines terminate entries; a conforming entry is always three
  lines long, so the file ends with a blank line
- The file header (lines before the first entry) should be preserved
  when updating
- Entries without a preceding metadata comment are valid Postfix
  aliases but lack metadata (legacy or hand-added entries)
- The right-hand side can be a comma-separated list of targets


### Limits

Comments are truncated with a warning beyond 5k (this needs to be in
compile time constants) UTF-8 characters, to prevent unbounded memory
use.

Alias names must be valid per the Alias Name Validation section
above.


## Operations

This file has a format and an in-memory representation. The key
operations are to be able to read and write legal files, and to error
on illegal entries (but still read as much of the file as possible).

Also, to the extend we can in Rust, make the internal representation
incapable of representing illegal data.
