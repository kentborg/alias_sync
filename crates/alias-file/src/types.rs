//! Core data types for the alias file format.

use chrono::NaiveDate;

/// Maximum length of a description in UTF-8 characters.
pub const MAX_DESCRIPTION_CHARS: usize = 5_000;

/// The separator between date and description (and between extra fields).
/// Space, em-dash (U+2014), space.
pub const METADATA_SEPARATOR: &str = " \u{2014} ";

/// The entire alias file in memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasFile {
    /// Header block (preserved verbatim, includes trailing newlines).
    pub header: String,
    /// Entries in file order.
    pub entries: Vec<FileEntry>,
}

/// A file entry: conforming, legacy alias, or other content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileEntry {
    /// A well-formed entry (metadata + alias + blank line).
    Conforming(AliasEntry),
    /// Alias line without our metadata (legacy/hand-added).
    LegacyAlias {
        alias: String,
        targets: Vec<String>,
        /// Original line text (for external files; normalized on write for our file).
        raw: String,
    },
    /// Non-alias content (comment lines, whitespace lines, unknown).
    Other(String),
}

/// A conforming alias entry with full metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasEntry {
    pub date: NaiveDate,
    pub description: String,
    pub alias: String,
    /// Right-hand side targets.
    pub targets: Vec<String>,
    /// Reserved for future fields (content after second ` \u{2014} `).
    pub extra_fields: Option<String>,
}

impl AliasFile {
    /// Create a new alias file with the standard header.
    ///
    /// `pkg_name` is passed as a parameter rather than using `env!` because
    /// this is a library crate.
    pub fn new_with_header(pkg_name: &str) -> Self {
        let header = format!(
            "\
# Auto-generated aliases managed by {pkg_name}
#
# New entries are added by sending specially formatted e-mail to
# makeaddress@<your-domain>. Each entry has a metadata comment
# (date and description) followed by the alias line.
# Format is particular - edit by hand only with care.
"
        );
        AliasFile {
            header,
            entries: Vec::new(),
        }
    }

    /// Append an entry to the end of the file.
    pub fn add_entry(&mut self, entry: AliasEntry) {
        self.entries.push(FileEntry::Conforming(entry));
    }

    /// Check whether an alias name exists (case-insensitive).
    ///
    /// Checks both Conforming and LegacyAlias entries.
    /// Other entries have no alias name and are never matched.
    pub fn contains_alias(&self, name: &str) -> bool {
        let lower = name.to_lowercase();
        self.entries.iter().any(|entry| match entry {
            FileEntry::Conforming(a) => a.alias.to_lowercase() == lower,
            FileEntry::LegacyAlias { alias, .. } => alias.to_lowercase() == lower,
            FileEntry::Other(_) => false,
        })
    }

    /// Find the entry holding a given alias name (case-insensitive).
    ///
    /// Returns the `FileEntry` variant so callers can pattern-match
    /// to extract metadata (Conforming) or just name+targets (LegacyAlias).
    pub fn find_entry(&self, name: &str) -> Option<&FileEntry> {
        let lower = name.to_lowercase();
        self.entries.iter().find(|entry| match entry {
            FileEntry::Conforming(a) => a.alias.to_lowercase() == lower,
            FileEntry::LegacyAlias { alias, .. } => alias.to_lowercase() == lower,
            FileEntry::Other(_) => false,
        })
    }

    /// Count of aliases (both conforming and legacy).
    pub fn alias_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| !matches!(entry, FileEntry::Other(_)))
            .count()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn make_conforming(alias: &str) -> AliasEntry {
        AliasEntry {
            date: NaiveDate::from_ymd_opt(2026, 1, 15).unwrap_or_default(),
            description: "test".into(),
            alias: alias.into(),
            targets: vec!["kentborg".into()],
            extra_fields: None,
        }
    }

    fn make_legacy(alias: &str) -> FileEntry {
        FileEntry::LegacyAlias {
            alias: alias.into(),
            targets: vec!["kentborg".into()],
            raw: format!("{alias}: kentborg"),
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
        af.add_entry(make_conforming("Kent-Foo"));
        assert!(af.contains_alias("kent-foo"));
        assert!(af.contains_alias("KENT-FOO"));
        assert!(af.contains_alias("Kent-Foo"));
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
}
