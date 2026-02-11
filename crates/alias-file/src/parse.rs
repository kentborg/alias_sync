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
    let lines: Vec<&str> = input.lines().collect();
    let mut header = String::new();
    let mut entries = Vec::new();
    let mut idx = 0;
    let mut in_header = true;

    while let Some(&line) = lines.get(idx) {
        // While in header, collect lines until we see a metadata comment or alias line
        if in_header {
            if is_metadata_comment(line) || is_alias_line(line) {
                in_header = false;
                // Don't increment idx -- process this line as an entry
                continue;
            }
            header.push_str(line);
            header.push('\n');
            idx += 1;
            continue;
        }

        // Metadata comment line?
        if is_metadata_comment(line) {
            let meta_line_number = idx + 1; // 1-based for warnings

            // Peek at the next line to see if it's an alias
            let next_idx = idx + 1;
            let next_is_alias = lines.get(next_idx).is_some_and(|next| is_alias_line(next));

            if next_is_alias {
                // Safety: we just checked next_idx is valid via .get().is_some_and()
                let next_line = match lines.get(next_idx) {
                    Some(l) => l,
                    None => {
                        idx += 1;
                        continue;
                    }
                };

                // Try to parse the metadata
                match parse_metadata(line, meta_line_number, &mut warnings) {
                    Some((date, description, extra_fields)) => {
                        let (alias, targets) = parse_alias_line(next_line);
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
                        let (alias, targets) = parse_alias_line(next_line);
                        entries.push(FileEntry::LegacyAlias {
                            alias,
                            targets,
                            raw: next_line.to_string(),
                        });
                        // The metadata line becomes Other
                        entries.push(FileEntry::Other(format!("{line}\n")));
                    }
                }
                idx = next_idx + 1;
                // Skip trailing blank line if present
                if lines.get(idx).is_some_and(|l| l.trim().is_empty()) {
                    idx += 1;
                }
            } else {
                // Orphaned metadata -- not followed by an alias line
                warnings.push(ParseWarning::OrphanedMetadata {
                    line_number: meta_line_number,
                    content: line.to_string(),
                });
                entries.push(FileEntry::Other(format!("{line}\n")));
                idx += 1;
            }
            continue;
        }

        // Plain alias line (no preceding metadata)?
        if is_alias_line(line) {
            let (alias, targets) = parse_alias_line(line);
            entries.push(FileEntry::LegacyAlias {
                alias,
                targets,
                raw: line.to_string(),
            });
            idx += 1;
            // Skip trailing blank line if present
            if lines.get(idx).is_some_and(|l| l.trim().is_empty()) {
                idx += 1;
            }
            continue;
        }

        // Everything else is Other
        entries.push(FileEntry::Other(format!("{line}\n")));
        idx += 1;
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
mod tests {
    use super::*;

    #[test]
    fn empty_input() {
        let (af, warnings) = parse("");
        assert!(af.header.is_empty());
        assert!(af.entries.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn header_only() {
        let input = "\
# Auto-generated aliases managed by alias_sync
#
# Some description
";
        let (af, warnings) = parse(input);
        assert_eq!(af.header, input);
        assert!(af.entries.is_empty());
        assert!(warnings.is_empty());
    }

    #[test]
    fn single_conforming_entry() {
        let input = "\
# header
# 2026-02-01 \u{2014} Buying from abebooks.com
kentborg-abebooks: kentborg

";
        let (af, warnings) = parse(input);
        assert_eq!(af.header, "# header\n");
        assert!(warnings.is_empty());
        assert_eq!(af.entries.len(), 1);
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => {
                assert_eq!(
                    a.date,
                    NaiveDate::from_ymd_opt(2026, 2, 1).unwrap_or_default()
                );
                assert_eq!(a.description, "Buying from abebooks.com");
                assert_eq!(a.alias, "kentborg-abebooks");
                assert_eq!(a.targets, vec!["kentborg"]);
                assert!(a.extra_fields.is_none());
            }
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn multiple_conforming_entries() {
        let input = "\
# 2026-02-01 \u{2014} First
alias-a: kentborg

# 2026-02-03 \u{2014} Second
alias-b: kentborg

";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        assert_eq!(af.alias_count(), 2);
    }

    #[test]
    fn legacy_alias_no_metadata() {
        let input = "\
old-alias: kentborg

";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        assert_eq!(af.entries.len(), 1);
        match af.entries.first() {
            Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
                assert_eq!(alias, "old-alias");
                assert_eq!(targets, &["kentborg"]);
            }
            other => panic!("expected LegacyAlias, got {other:?}"),
        }
    }

    #[test]
    fn mixed_entries() {
        let input = "\
# header
# 2026-02-01 \u{2014} Conforming one
new-alias: kentborg

old-alias: user1, user2

# just a stray comment
";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        assert_eq!(af.header, "# header\n");
        assert_eq!(af.alias_count(), 2); // one conforming, one legacy
        // The stray comment is Other
        assert_eq!(af.entries.len(), 3);
        assert!(matches!(af.entries.last(), Some(FileEntry::Other(_))));
    }

    #[test]
    fn orphaned_metadata_warning() {
        let input = "\
# 2026-02-01 \u{2014} This has no alias after it
# just a comment
";
        let (af, warnings) = parse(input);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            warnings.first(),
            Some(ParseWarning::OrphanedMetadata { line_number: 1, .. })
        ));
        // Both lines should be Other
        assert_eq!(af.entries.len(), 2);
    }

    #[test]
    fn invalid_date_warning_legacy_fallback() {
        let input = "\
# 9999-99-99 \u{2014} Bad date
bad-date-alias: kentborg

";
        let (af, warnings) = parse(input);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            warnings.first(),
            Some(ParseWarning::InvalidDate { line_number: 1, .. })
        ));
        // The alias should be a LegacyAlias, and the metadata becomes Other
        let mut found_legacy = false;
        let mut found_other = false;
        for entry in &af.entries {
            match entry {
                FileEntry::LegacyAlias { alias, .. } => {
                    assert_eq!(alias, "bad-date-alias");
                    found_legacy = true;
                }
                FileEntry::Other(_) => found_other = true,
                _ => {}
            }
        }
        assert!(found_legacy, "should have LegacyAlias");
        assert!(found_other, "should have Other for bad metadata");
    }

    #[test]
    fn extra_fields_preserved() {
        let input = "\
# 2026-02-01 \u{2014} Description \u{2014} extra-field-data
with-extra: kentborg

";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => {
                assert_eq!(a.description, "Description");
                assert_eq!(a.extra_fields.as_deref(), Some("extra-field-data"));
            }
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn description_truncation() {
        let long_desc = "x".repeat(6000);
        let input = format!("# 2026-02-01 \u{2014} {long_desc}\ntruncated: kentborg\n\n");
        let (af, warnings) = parse(&input);
        assert_eq!(warnings.len(), 1);
        assert!(matches!(
            warnings.first(),
            Some(ParseWarning::DescriptionTruncated {
                original_len: 6000,
                ..
            })
        ));
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => {
                assert_eq!(a.description.chars().count(), MAX_DESCRIPTION_CHARS);
            }
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn description_at_limit_no_warning() {
        let desc = "x".repeat(MAX_DESCRIPTION_CHARS);
        let input = format!("# 2026-02-01 \u{2014} {desc}\nat-limit: kentborg\n\n");
        let (_, warnings) = parse(&input);
        assert!(warnings.is_empty());
    }

    #[test]
    fn multi_target_alias() {
        let input = "\
# 2026-02-01 \u{2014} Multi-target
multi: alice, bob, charlie

";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => {
                assert_eq!(a.targets, vec!["alice", "bob", "charlie"]);
            }
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn whitespace_variations_in_targets() {
        let input = "\
# 2026-02-01 \u{2014} Spacing
spaced:   alice  ,  bob  ,  charlie

";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => {
                assert_eq!(a.targets, vec!["alice", "bob", "charlie"]);
            }
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn alias_name_lowercased_on_parse() {
        let input = "\
# 2026-02-01 \u{2014} Mixed case
Kent-Foo: kentborg

";
        let (af, _) = parse(input);
        match af.entries.first() {
            Some(FileEntry::Conforming(a)) => assert_eq!(a.alias, "kent-foo"),
            other => panic!("expected Conforming, got {other:?}"),
        }
    }

    #[test]
    fn is_metadata_comment_true() {
        assert!(is_metadata_comment("# 2026-02-01 \u{2014} desc"));
        assert!(is_metadata_comment("  # 2026-02-01 \u{2014} desc"));
    }

    #[test]
    fn is_metadata_comment_false() {
        assert!(!is_metadata_comment("# just a comment"));
        assert!(!is_metadata_comment("# 2026-0201 bad format"));
        assert!(!is_metadata_comment("not a comment"));
        assert!(!is_metadata_comment(""));
    }

    #[test]
    fn is_alias_line_true() {
        assert!(is_alias_line("foo: bar"));
        assert!(is_alias_line("foo-bar: baz, qux"));
    }

    #[test]
    fn is_alias_line_false() {
        assert!(!is_alias_line("# comment"));
        assert!(!is_alias_line(""));
        assert!(!is_alias_line("   "));
        assert!(!is_alias_line("no colon here"));
        assert!(!is_alias_line(": no name"));
    }

    #[test]
    fn header_ends_at_first_entry() {
        let input = "\
# Auto-generated aliases managed by alias_sync
#
# Description line
# 2026-02-01 \u{2014} First entry
first: kentborg

";
        let (af, _) = parse(input);
        assert_eq!(
            af.header,
            "# Auto-generated aliases managed by alias_sync\n#\n# Description line\n"
        );
        assert_eq!(af.alias_count(), 1);
    }

    #[test]
    fn no_trailing_newline_input() {
        let input = "# 2026-02-01 \u{2014} No trailing newline\nno-newline: kentborg";
        let (af, warnings) = parse(input);
        assert!(warnings.is_empty());
        assert_eq!(af.alias_count(), 1);
    }
}
