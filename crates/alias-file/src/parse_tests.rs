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
