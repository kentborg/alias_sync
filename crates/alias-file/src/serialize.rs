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
#[path = "serialize_tests.rs"]
mod tests;
