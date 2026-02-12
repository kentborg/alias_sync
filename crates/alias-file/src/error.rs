//! Error and warning types for alias file operations.

use thiserror::Error;

/// Warnings emitted during parsing (non-fatal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseWarning {
    /// A metadata comment was not followed by an alias line.
    OrphanedMetadata { line_number: usize, content: String },
    /// The date in a metadata comment could not be parsed.
    InvalidDate {
        line_number: usize,
        date_str: String,
    },
    /// A description was truncated to the maximum length.
    DescriptionTruncated {
        line_number: usize,
        original_len: usize,
    },
}

impl std::fmt::Display for ParseWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseWarning::OrphanedMetadata {
                line_number,
                content,
            } => {
                write!(
                    f,
                    "line {line_number}: orphaned metadata comment: {content}"
                )
            }
            ParseWarning::InvalidDate {
                line_number,
                date_str,
            } => {
                write!(
                    f,
                    "line {line_number}: invalid date in metadata: {date_str}"
                )
            }
            ParseWarning::DescriptionTruncated {
                line_number,
                original_len,
            } => {
                write!(
                    f,
                    "line {line_number}: description truncated from {original_len} characters"
                )
            }
        }
    }
}

/// Error returned when an alias name is invalid.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid alias name: {reason}")]
pub struct AliasNameError {
    /// What was wrong with the name.
    pub reason: String,
}

#[cfg(test)]
#[path = "error_tests.rs"]
mod tests;
