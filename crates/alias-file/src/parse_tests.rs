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
# 2026-02-01 \u{2014} Online shopping account
user-shop123: jdoe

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
            assert_eq!(a.description, "Online shopping account");
            assert_eq!(a.alias, "user-shop123");
            assert_eq!(a.targets, vec!["jdoe"]);
            assert!(a.extra_fields.is_none());
        }
        other => panic!("expected Conforming, got {other:?}"),
    }
}

#[test]
fn multiple_conforming_entries() {
    let input = "\
# 2026-02-01 \u{2014} First
alias-a: jdoe

# 2026-02-03 \u{2014} Second
alias-b: jdoe

";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 2);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "alias-a");
            assert_eq!(a.description, "First");
        }
        other => panic!("expected Conforming for first entry, got {other:?}"),
    }
    match af.entries.last() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "alias-b");
            assert_eq!(a.description, "Second");
        }
        other => panic!("expected Conforming for second entry, got {other:?}"),
    }
}

#[test]
fn legacy_alias_no_metadata() {
    let input = "\
old-alias: jdoe

";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "old-alias");
            assert_eq!(targets, &["jdoe"]);
        }
        other => panic!("expected LegacyAlias, got {other:?}"),
    }
}

#[test]
fn mixed_entries() {
    let input = "\
# header
# 2026-02-01 \u{2014} Conforming one
new-alias: jdoe

old-alias: user1, user2

# just a stray comment
";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.header, "# header\n");
    assert_eq!(af.entries.len(), 3);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "new-alias");
            assert_eq!(a.description, "Conforming one");
        }
        other => panic!("expected Conforming for entry 0, got {other:?}"),
    }
    match af.entries.get(1) {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "old-alias");
            assert_eq!(targets, &["user1", "user2"]);
        }
        other => panic!("expected LegacyAlias for entry 1, got {other:?}"),
    }
    match af.entries.get(2) {
        Some(FileEntry::Other(text)) => {
            assert_eq!(text, "# just a stray comment\n");
        }
        other => panic!("expected Other for entry 2, got {other:?}"),
    }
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
    assert_eq!(af.entries.len(), 2);
    match af.entries.first() {
        Some(FileEntry::Other(text)) => {
            assert_eq!(text, "# 2026-02-01 \u{2014} This has no alias after it\n");
        }
        other => panic!("expected Other for entry 0, got {other:?}"),
    }
    match af.entries.get(1) {
        Some(FileEntry::Other(text)) => {
            assert_eq!(text, "# just a comment\n");
        }
        other => panic!("expected Other for entry 1, got {other:?}"),
    }
}

#[test]
fn invalid_date_warning_legacy_fallback() {
    let input = "\
# 9999-99-99 \u{2014} Bad date
bad-date-alias: jdoe

";
    let (af, warnings) = parse(input);
    assert_eq!(warnings.len(), 1);
    assert!(matches!(
        warnings.first(),
        Some(ParseWarning::InvalidDate { line_number: 1, .. })
    ));
    assert_eq!(af.entries.len(), 2);
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "bad-date-alias");
            assert_eq!(targets, &["jdoe"]);
        }
        other => panic!("expected LegacyAlias for entry 0, got {other:?}"),
    }
    match af.entries.get(1) {
        Some(FileEntry::Other(text)) => {
            assert_eq!(text, "# 9999-99-99 \u{2014} Bad date\n");
        }
        other => panic!("expected Other for entry 1, got {other:?}"),
    }
}

#[test]
fn extra_fields_preserved() {
    let input = "\
# 2026-02-01 \u{2014} Description \u{2014} extra-field-data
with-extra: jdoe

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
    let input = format!("# 2026-02-01 \u{2014} {long_desc}\ntruncated: jdoe\n\n");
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
    let input = format!("# 2026-02-01 \u{2014} {desc}\nat-limit: jdoe\n\n");
    let (af, warnings) = parse(&input);
    assert!(warnings.is_empty());
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "at-limit");
            assert_eq!(a.description.chars().count(), MAX_DESCRIPTION_CHARS);
        }
        other => panic!("expected Conforming, got {other:?}"),
    }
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
Mixed-Case: jdoe

";
    let (af, _) = parse(input);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => assert_eq!(a.alias, "mixed-case"),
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
first: jdoe

";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(
        af.header,
        "# Auto-generated aliases managed by alias_sync\n#\n# Description line\n"
    );
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "first");
            assert_eq!(a.description, "First entry");
        }
        other => panic!("expected Conforming, got {other:?}"),
    }
}

#[test]
fn no_trailing_newline_input() {
    let input = "# 2026-02-01 \u{2014} No trailing newline\nno-newline: jdoe";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "no-newline");
            assert_eq!(a.description, "No trailing newline");
        }
        other => panic!("expected Conforming, got {other:?}"),
    }
}

#[test]
fn continuation_line_legacy() {
    let input = "\
long-list: user1,
           user2, user3
";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "long-list");
            assert_eq!(targets, &["user1", "user2", "user3"]);
        }
        other => panic!("expected LegacyAlias, got {other:?}"),
    }
}

#[test]
fn multiple_continuation_lines() {
    let input = "\
big-list: alice,
          bob,
          charlie,
          dave
";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "big-list");
            assert_eq!(targets, &["alice", "bob", "charlie", "dave"]);
        }
        other => panic!("expected LegacyAlias, got {other:?}"),
    }
}

#[test]
fn tab_continuation() {
    let input = "tab-list: user1,\n\tuser2, user3\n";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "tab-list");
            assert_eq!(targets, &["user1", "user2", "user3"]);
        }
        other => panic!("expected LegacyAlias, got {other:?}"),
    }
}

#[test]
fn continuation_with_metadata() {
    let input = "\
# 2026-02-01 \u{2014} Mailing list
team: alice,
      bob,
      charlie

";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    assert_eq!(af.entries.len(), 1);
    match af.entries.first() {
        Some(FileEntry::Conforming(a)) => {
            assert_eq!(a.alias, "team");
            assert_eq!(a.description, "Mailing list");
            assert_eq!(a.targets, &["alice", "bob", "charlie"]);
        }
        other => panic!("expected Conforming, got {other:?}"),
    }
}

#[test]
fn continuation_round_trip_normalizes() {
    let input = "\
multi: alice,
       bob,
       charlie
";
    let (af, _) = parse(input);
    let output = af.serialize();
    assert!(output.contains("multi: alice, bob, charlie"));
    assert!(!output.contains("       "));
}

#[test]
fn blank_line_stops_continuation() {
    let input = "\
first: user1

       not-a-continuation: user2
";
    let (af, warnings) = parse(input);
    assert!(warnings.is_empty());
    match af.entries.first() {
        Some(FileEntry::LegacyAlias { alias, targets, .. }) => {
            assert_eq!(alias, "first");
            assert_eq!(targets, &["user1"]);
        }
        other => panic!("expected LegacyAlias for entry 0, got {other:?}"),
    }
}

#[test]
fn is_continuation_line_true() {
    assert!(is_continuation_line("  continued"));
    assert!(is_continuation_line("\tcontinued"));
    assert!(is_continuation_line("  user1, user2"));
}

#[test]
fn is_continuation_line_false() {
    assert!(!is_continuation_line(""));
    assert!(!is_continuation_line("   "));
    assert!(!is_continuation_line("\t  "));
    assert!(!is_continuation_line("alias: target"));
    assert!(!is_continuation_line("# comment"));
}
