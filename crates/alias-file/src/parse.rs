//! Parser for the alias file text format.
//!
//! Reads text line-by-line and produces an `AliasFile` plus any warnings.
//! The parser does NOT call `validate_alias_name` -- it accepts any Postfix
//! alias syntax. Validation is for creating new aliases, not reading files.

use chrono::NaiveDate;

use crate::error::ParseWarning;
use crate::types::{AliasEntry, AliasFile, FileEntry, MAX_DESCRIPTION_CHARS, METADATA_SEPARATOR};

/// Parse alias file text into an `AliasFile` and any warnings.
///
/// Handles conforming entries (metadata comment + alias line + blank),
/// legacy aliases (alias line without metadata), and other content.
pub fn parse(input: &str) -> (AliasFile, Vec<ParseWarning>) {
    let mut warnings = Vec::new();
    let mut lines = input.lines().enumerate().peekable();
    let mut header = String::new();
    let mut entries = Vec::new();
    let mut in_header = true;

    while let Some(&(line_idx, line)) = lines.peek() {
        // While in header, collect lines until we see a metadata comment or alias line
        if in_header {
            if is_metadata_comment(line) || is_alias_line(line) {
                in_header = false;
                // Don't consume -- process this line as an entry
                continue;
            }
            header.push_str(line);
            header.push('\n');
            lines.next();
            continue;
        }

        // Consume the current line now that we've peeked at it
        lines.next();

        // Metadata comment line?
        if is_metadata_comment(line) {
            let meta_line_number = line_idx + 1; // 1-based for warnings

            // Peek at the next line to see if it's an alias
            let next_is_alias = lines.peek().is_some_and(|&(_, next)| is_alias_line(next));

            if next_is_alias {
                // Consume the alias line
                let (_, alias_line) = lines.next().unwrap_or_default();

                // Try to parse the metadata
                match parse_metadata(line, meta_line_number, &mut warnings) {
                    Some((date, description, extra_fields)) => {
                        let (alias, mut targets) = parse_alias_line(alias_line);
                        consume_continuations(&mut lines, &mut targets);
                        entries.push(FileEntry::Conforming(AliasEntry {
                            date,
                            description,
                            alias,
                            targets,
                            extra_fields,
                        }));
                    }
                    None => {
                        // Invalid date -- fallback to LegacyAlias
                        let (alias, mut targets) = parse_alias_line(alias_line);
                        consume_continuations(&mut lines, &mut targets);
                        entries.push(FileEntry::LegacyAlias {
                            alias,
                            targets,
                            raw: alias_line.to_string(),
                        });
                        // The metadata line becomes Other
                        entries.push(FileEntry::Other(format!("{line}\n")));
                    }
                }
                // Skip trailing blank line if present
                if lines.peek().is_some_and(|&(_, l)| l.trim().is_empty()) {
                    lines.next();
                }
            } else {
                // Orphaned metadata -- not followed by an alias line
                warnings.push(ParseWarning::OrphanedMetadata {
                    line_number: meta_line_number,
                    content: line.to_string(),
                });
                entries.push(FileEntry::Other(format!("{line}\n")));
            }
            continue;
        }

        // Plain alias line (no preceding metadata)?
        if is_alias_line(line) {
            let (alias, mut targets) = parse_alias_line(line);
            consume_continuations(&mut lines, &mut targets);
            entries.push(FileEntry::LegacyAlias {
                alias,
                targets,
                raw: line.to_string(),
            });
            // Skip trailing blank line if present
            if lines.peek().is_some_and(|&(_, l)| l.trim().is_empty()) {
                lines.next();
            }
            continue;
        }

        // Everything else is Other
        entries.push(FileEntry::Other(format!("{line}\n")));
    }

    (AliasFile { header, entries }, warnings)
}

/// Check if a line looks like our metadata comment: `# YYYY-MM-DD \u{2014} ...`
fn is_metadata_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("# ") {
        return false;
    }
    // Must have at least "# YYYY-MM-DD" (12 chars after "# ")
    let Some(rest) = trimmed.get(2..) else {
        return false;
    };
    if rest.len() < 10 {
        return false;
    }
    let Some(date_part) = rest.get(..10) else {
        return false;
    };
    looks_like_date(date_part) && date_separator_follows(rest)
}

/// Quick check if a 10-byte string looks like YYYY-MM-DD.
fn looks_like_date(s: &str) -> bool {
    // We know s.len() == 10 from caller, but use .get() to satisfy clippy.
    let bytes = s.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    let (Some(&b4), Some(&b7)) = (bytes.get(4), bytes.get(7)) else {
        return false;
    };
    bytes
        .get(..4)
        .is_some_and(|b| b.iter().all(|c| c.is_ascii_digit()))
        && b4 == b'-'
        && bytes
            .get(5..7)
            .is_some_and(|b| b.iter().all(|c| c.is_ascii_digit()))
        && b7 == b'-'
        && bytes
            .get(8..10)
            .is_some_and(|b| b.iter().all(|c| c.is_ascii_digit()))
}

/// After the date, there should be the metadata separator or end of line.
fn date_separator_follows(after_hash_space: &str) -> bool {
    if after_hash_space.len() == 10 {
        // Just a date, no description
        return true;
    }
    after_hash_space
        .get(10..)
        .is_some_and(|rest| rest.starts_with(METADATA_SEPARATOR))
}

/// Parse metadata from a comment line. Returns None if date is invalid.
fn parse_metadata(
    line: &str,
    line_number: usize,
    warnings: &mut Vec<ParseWarning>,
) -> Option<(NaiveDate, String, Option<String>)> {
    let trimmed = line.trim_start();
    let after_hash = trimmed.get(2..)?; // skip "# "
    let date_str = after_hash.get(..10)?;

    let date = match NaiveDate::parse_from_str(date_str, "%Y-%m-%d") {
        Ok(d) => d,
        Err(_) => {
            warnings.push(ParseWarning::InvalidDate {
                line_number,
                date_str: date_str.to_string(),
            });
            return None;
        }
    };

    if after_hash.len() <= 10 {
        // Date only, no description
        return Some((date, String::new(), None));
    }

    // Skip the first separator
    let rest = after_hash.get(10 + METADATA_SEPARATOR.len()..)?;

    // Check for extra fields (second separator)
    let (description, extra_fields) = if let Some(pos) = rest.find(METADATA_SEPARATOR) {
        let desc = rest.get(..pos).unwrap_or_default();
        let extra = rest
            .get(pos + METADATA_SEPARATOR.len()..)
            .unwrap_or_default();
        (desc.to_string(), Some(extra.to_string()))
    } else {
        (rest.to_string(), None)
    };

    // Truncate description if too long
    let description = if description.chars().count() > MAX_DESCRIPTION_CHARS {
        warnings.push(ParseWarning::DescriptionTruncated {
            line_number,
            original_len: description.chars().count(),
        });
        description.chars().take(MAX_DESCRIPTION_CHARS).collect()
    } else {
        description
    };

    Some((date, description, extra_fields))
}

/// Check if a line looks like a Postfix alias line (contains a colon with
/// something before it, and the part before the colon has no spaces).
fn is_alias_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    match trimmed.find(':') {
        Some(pos) if pos > 0 => {
            let name_part = trimmed.get(..pos).unwrap_or_default();
            // Alias name should not contain spaces
            !name_part.contains(' ')
        }
        _ => false,
    }
}

/// Check if a line is a continuation line (starts with whitespace, is not blank).
///
/// In Postfix alias files, a line that begins with a space or tab is
/// appended to the previous logical line.
fn is_continuation_line(line: &str) -> bool {
    !line.is_empty() && line.starts_with([' ', '\t']) && !line.trim().is_empty()
}

/// Consume continuation lines from the iterator and append their targets.
fn consume_continuations(
    lines: &mut std::iter::Peekable<std::iter::Enumerate<std::str::Lines<'_>>>,
    targets: &mut Vec<String>,
) {
    while lines
        .peek()
        .is_some_and(|&(_, next_line)| is_continuation_line(next_line))
    {
        let (_, cont_line) = lines.next().unwrap_or_default();
        let new_targets = cont_line
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        targets.extend(new_targets);
    }
}

/// Parse an alias line into (name, targets).
fn parse_alias_line(line: &str) -> (String, Vec<String>) {
    let trimmed = line.trim();
    match trimmed.find(':') {
        Some(pos) => {
            let name = trimmed.get(..pos).unwrap_or_default().trim().to_lowercase();
            let rhs = trimmed.get(pos + 1..).unwrap_or_default();
            let targets: Vec<String> = rhs
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect();
            (name, targets)
        }
        None => (trimmed.to_lowercase(), Vec::new()),
    }
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
