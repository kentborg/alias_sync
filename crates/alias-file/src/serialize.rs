//! Serialization of `AliasFile` to normalized text.

use crate::normalize::format_alias_line;
use crate::types::{AliasFile, FileEntry, METADATA_SEPARATOR};

impl AliasFile {
    /// Serialize the alias file to a normalized string.
    ///
    /// - Header is written verbatim.
    /// - Conforming entries: metadata comment + normalized alias line + blank line.
    /// - Legacy aliases: normalized alias line + blank line.
    /// - Other entries: written verbatim.
    pub fn serialize(&self) -> String {
        let mut output = self.header.clone();

        for entry in &self.entries {
            match entry {
                FileEntry::Conforming(a) => {
                    // Metadata comment
                    output.push_str("# ");
                    output.push_str(&a.date.to_string());
                    output.push_str(METADATA_SEPARATOR);
                    output.push_str(&escape_em_dash(&a.description));
                    if let Some(extra) = &a.extra_fields {
                        output.push_str(METADATA_SEPARATOR);
                        output.push_str(extra);
                    }
                    output.push('\n');

                    // Normalized alias line
                    output.push_str(&format_alias_line(&a.alias, &a.targets));
                    output.push('\n');

                    // Blank separator line
                    output.push('\n');
                }
                FileEntry::LegacyAlias { alias, targets, .. } => {
                    // Normalized alias line (raw is ignored)
                    output.push_str(&format_alias_line(alias, targets));
                    output.push('\n');

                    // Blank separator line
                    output.push('\n');
                }
                FileEntry::Other(text) => {
                    output.push_str(text);
                }
            }
        }

        output
    }
}

/// Replace ` \u{2014} ` (space-em-dash-space) with ` - ` in descriptions
/// to avoid breaking the metadata format.
fn escape_em_dash(s: &str) -> String {
    s.replace(METADATA_SEPARATOR, " - ")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use chrono::NaiveDate;

    use crate::parse::parse;
    use crate::types::{AliasEntry, AliasFile, FileEntry};

    #[test]
    fn round_trip_conforming() {
        let input = "\
# Auto-generated aliases managed by alias_sync
#
# Description line
# 2026-02-01 \u{2014} Buying from abebooks.com
kentborg-abebooks: kentborg

# 2026-02-03 \u{2014} Newsletter signup
kentborg-news: kentborg

";
        let (parsed, warnings) = parse(input);
        assert!(warnings.is_empty());
        let serialized = parsed.serialize();
        let (reparsed, warnings2) = parse(&serialized);
        assert!(warnings2.is_empty());
        assert_eq!(parsed, reparsed);
    }

    #[test]
    fn round_trip_legacy() {
        let input = "\
old-alias: bob, alice

";
        let (parsed, _) = parse(input);
        let serialized = parsed.serialize();
        let (reparsed, _) = parse(&serialized);
        // After serialization, legacy aliases are normalized (targets sorted)
        assert_eq!(parsed.alias_count(), reparsed.alias_count());
        // Targets should be sorted
        assert!(serialized.contains("old-alias: alice, bob"));
    }

    #[test]
    fn round_trip_other_preserved() {
        let input = "\
# header
# just a stray comment
";
        let (parsed, _) = parse(input);
        let serialized = parsed.serialize();
        assert_eq!(serialized, input);
    }

    #[test]
    fn conforming_exact_format() {
        let mut af = AliasFile::new_with_header("alias_sync");
        af.add_entry(AliasEntry {
            date: NaiveDate::from_ymd_opt(2026, 3, 15).unwrap_or_default(),
            description: "Test entry".into(),
            alias: "test-alias".into(),
            targets: vec!["kentborg".into()],
            extra_fields: None,
        });
        let output = af.serialize();
        assert!(output.contains("# 2026-03-15 \u{2014} Test entry\n"));
        assert!(output.contains("test-alias: kentborg\n"));
        // Should end with blank line after entry
        assert!(output.ends_with("kentborg\n\n"));
    }

    #[test]
    fn em_dash_escaped_in_description() {
        let mut af = AliasFile {
            header: String::new(),
            entries: Vec::new(),
        };
        af.add_entry(AliasEntry {
            date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap_or_default(),
            description: "foo \u{2014} bar".into(),
            alias: "test".into(),
            targets: vec!["kentborg".into()],
            extra_fields: None,
        });
        let output = af.serialize();
        // The description's em-dash should be escaped to hyphen
        assert!(output.contains("# 2026-01-01 \u{2014} foo - bar\n"));
        // Should NOT contain double em-dash separators in the metadata
        let meta_line = output
            .lines()
            .find(|l| l.starts_with('#'))
            .expect("metadata line");
        // Count occurrences of the separator in the metadata line
        let sep = " \u{2014} ";
        let count = meta_line.matches(sep).count();
        assert_eq!(
            count, 1,
            "should have exactly one separator (date-desc), not more"
        );
    }

    #[test]
    fn extra_fields_round_trip() {
        let input = "\
# 2026-02-01 \u{2014} Description \u{2014} extra-data-here
with-extra: kentborg

";
        let (parsed, warnings) = parse(input);
        assert!(warnings.is_empty());
        let serialized = parsed.serialize();
        assert!(serialized.contains("\u{2014} Description \u{2014} extra-data-here"));
        let (reparsed, _) = parse(&serialized);
        assert_eq!(parsed, reparsed);
    }

    #[test]
    fn legacy_alias_normalized_on_write() {
        let af = AliasFile {
            header: String::new(),
            entries: vec![FileEntry::LegacyAlias {
                alias: "old".into(),
                targets: vec!["charlie".into(), "alice".into(), "bob".into()],
                raw: "old:   charlie,alice, bob".into(),
            }],
        };
        let output = af.serialize();
        // Should be normalized format, not the raw line
        assert!(output.contains("old: alice, bob, charlie"));
        assert!(!output.contains("old:   charlie,alice, bob"));
    }

    #[test]
    fn empty_file_serialization() {
        let af = AliasFile {
            header: String::new(),
            entries: Vec::new(),
        };
        assert_eq!(af.serialize(), "");
    }

    #[test]
    fn header_preserved() {
        let af = AliasFile::new_with_header("my_pkg");
        let output = af.serialize();
        assert!(output.starts_with("# Auto-generated aliases managed by my_pkg"));
    }

    #[test]
    fn multi_target_normalized() {
        let mut af = AliasFile {
            header: String::new(),
            entries: Vec::new(),
        };
        af.add_entry(AliasEntry {
            date: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap_or_default(),
            description: "mixed targets".into(),
            alias: "complex".into(),
            targets: vec![
                "|/usr/bin/filter".into(),
                "kentborg".into(),
                "/var/spool/mail".into(),
            ],
            extra_fields: None,
        });
        let output = af.serialize();
        // Targets should be sorted: address, file, command
        assert!(output.contains("complex: kentborg, /var/spool/mail, |/usr/bin/filter"));
    }
}
