# Plan: Alias File Continuation Line Support

## Problem

Postfix alias files support continuation lines: a line starting with
whitespace (space or tab) is a continuation of the previous logical
line. Example:

```
long-list:  user1,
            user2,
            user3
```

Our parser treats each physical line independently, so continuation
lines fall through to `FileEntry::Other` and their targets are lost.
Round-tripping (parse → serialize) silently drops targets.

## Scope

All changes are in `crates/alias-file/src/parse.rs` and its test
companion `parse_tests.rs`. No other files need modification.

## Design

### Key insight

Continuation lines are not alias lines (no `name:` prefix), so
`is_alias_line()` correctly rejects them. The fix is to **consume
continuation lines after consuming an alias line** and merge their
content into the targets list.

### Helper function

```rust
/// Check if a line is a continuation (starts with whitespace, non-blank).
fn is_continuation_line(line: &str) -> bool {
    !line.is_empty()
        && line.starts_with(|c: char| c == ' ' || c == '\t')
        && !line.trim().is_empty()
}
```

### Continuation-consuming helper

```rust
/// Consume continuation lines from the iterator and parse their
/// comma-separated targets, appending to `targets`.
fn consume_continuations(
    lines: &mut Peekable<...>,
    targets: &mut Vec<String>,
) { ... }
```

Peek at the next line; if `is_continuation_line`, consume it, split
on commas, trim each piece, filter empties, push onto `targets`.
Repeat until the next line is not a continuation.

### Call sites (two)

1. **Conforming entry path** (after `parse_alias_line` at ~line 54):
   call `consume_continuations` to extend the targets.

2. **Legacy alias path** (after `parse_alias_line` at ~line 92):
   same.

### Serialization

No changes needed. `format_alias_line` already joins all targets
onto one line with `, `. Continuation lines are normalized away on
round-trip. This is the correct behavior — our file format uses
single-line aliases.

### `LegacyAlias.raw`

The `raw` field stores only the first physical line. This is
acceptable because the serializer uses `format_alias_line` (which
rebuilds from the `targets` vec), not `raw`.

## Tests to add

1. **Single continuation line** — alias with targets split across
   two lines. Verify all targets are captured.

2. **Multiple continuation lines** — three or more physical lines.
   Verify all targets are captured.

3. **Tab-indented continuation** — use tab instead of spaces.

4. **Continuation with metadata (conforming)** — metadata comment +
   alias with continuation. Verify it parses as Conforming with all
   targets.

5. **Round-trip preservation** — parse a file with continuations,
   serialize, verify the output contains all targets on single lines.

6. **Continuation after legacy alias** — no metadata, just alias
   with continuation.

7. **Blank line stops continuation** — verify a blank line after the
   alias line prevents the next indented line from being treated as
   continuation.

## Risk

LOW. The change is additive (new lines are consumed that were
previously treated as Other). Existing files without continuations
parse identically. The serializer is unchanged.
