#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn make_conforming(alias: &str) -> AliasEntry {
    AliasEntry {
        date: NaiveDate::from_ymd_opt(2026, 1, 15).unwrap_or_default(),
        description: "test".into(),
        alias: alias.into(),
        targets: vec!["jdoe".into()],
        extra_fields: None,
    }
}

fn make_legacy(alias: &str) -> FileEntry {
    FileEntry::LegacyAlias {
        alias: alias.into(),
        targets: vec!["jdoe".into()],
        raw: format!("{alias}: jdoe"),
    }
}

#[test]
fn new_with_header_contains_pkg_name() {
    let af = AliasFile::new_with_header("test_pkg");
    assert!(af.header.contains("test_pkg"));
    assert!(af.entries.is_empty());
}

#[test]
fn add_entry_appends() {
    let mut af = AliasFile::new_with_header("test");
    af.add_entry(make_conforming("foo"));
    af.add_entry(make_conforming("bar"));
    assert_eq!(af.entries.len(), 2);
    // Second entry should be "bar"
    match &af.entries[1] {
        FileEntry::Conforming(a) => assert_eq!(a.alias, "bar"),
        _ => panic!("expected Conforming"),
    }
}

#[test]
fn contains_alias_case_insensitive() {
    let mut af = AliasFile::new_with_header("test");
    af.add_entry(make_conforming("Mixed-Case"));
    assert!(af.contains_alias("mixed-case"));
    assert!(af.contains_alias("MIXED-CASE"));
    assert!(af.contains_alias("Mixed-Case"));
}

#[test]
fn contains_alias_finds_legacy() {
    let mut af = AliasFile::new_with_header("test");
    af.entries.push(make_legacy("old-alias"));
    assert!(af.contains_alias("old-alias"));
    assert!(af.contains_alias("OLD-ALIAS"));
}

#[test]
fn contains_alias_ignores_other() {
    let mut af = AliasFile::new_with_header("test");
    af.entries.push(FileEntry::Other("# some comment\n".into()));
    assert!(!af.contains_alias("some"));
    assert!(!af.contains_alias("comment"));
}

#[test]
fn contains_alias_not_found() {
    let mut af = AliasFile::new_with_header("test");
    af.add_entry(make_conforming("exists"));
    assert!(!af.contains_alias("missing"));
}

#[test]
fn find_entry_conforming() {
    let mut af = AliasFile::new_with_header("test");
    af.add_entry(make_conforming("my-alias"));
    let found = af.find_entry("MY-ALIAS");
    assert!(found.is_some());
    match found {
        Some(FileEntry::Conforming(a)) => assert_eq!(a.alias, "my-alias"),
        _ => panic!("expected Conforming"),
    }
}

#[test]
fn find_entry_legacy() {
    let mut af = AliasFile::new_with_header("test");
    af.entries.push(make_legacy("legacy-one"));
    let found = af.find_entry("legacy-one");
    assert!(found.is_some());
    assert!(matches!(found, Some(FileEntry::LegacyAlias { .. })));
}

#[test]
fn find_entry_none() {
    let af = AliasFile::new_with_header("test");
    assert!(af.find_entry("anything").is_none());
}

#[test]
fn alias_count_mixed() {
    let mut af = AliasFile::new_with_header("test");
    af.add_entry(make_conforming("a"));
    af.entries.push(make_legacy("b"));
    af.entries.push(FileEntry::Other("# comment\n".into()));
    af.add_entry(make_conforming("c"));
    assert_eq!(af.alias_count(), 3);
}

#[test]
fn alias_count_empty() {
    let af = AliasFile::new_with_header("test");
    assert_eq!(af.alias_count(), 0);
}
