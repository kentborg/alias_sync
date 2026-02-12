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
#[path = "types_tests.rs"]
mod tests;
