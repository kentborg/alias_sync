# Alias File Format Specification

## Location

`/etc/postfix/auto_aliases`

Same path on both servers.

## File Header

The file begins with an explanatory header:

```
# Auto-generated aliases managed by [TBD program name]
#
# New entries are added by sending specially formatted email to [TBD].
# Each entry has a metadata comment (date and description) followed by
# the alias line. Format is particular - edit by hand only with care.
#
# See: [TBD further information]
```

## Entry Format

Each alias entry consists of:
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



## Metadata Comment Format

```
# YYYY-MM-DD — description
```

- **Date**: ISO 8601 format (`YYYY-MM-DD`), UTC
- **Separator**: space-em-dash-space (` — `, U+2014)
- **Description**: free text provided by user when creating the alias

### Escaping

If the user's description contains ` — ` (space-em-dash-space), it is silently converted to ` - ` (space-hyphen-space) to avoid breaking the format.

## Extensibility

Future fields may be added after a second ` — ` separator, though the
format after that second separator is TBD. For now, only date and
description are used.

## Postfix Integration

This file is used in addition to `/etc/aliases`. Postfix must be configured to read from this file (via `postalias` to build the database).

## Parsing Notes

- Comment line always immediately precedes its alias line
- Blank lines separate entries
- The file header (lines before the first entry) should be preserved when updating
- Entries without a preceding metadata comment are valid Postfix aliases but lack metadata (legacy or hand-added entries)
- The right hand side value can be a comma separated list
