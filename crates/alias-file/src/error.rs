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
mod tests {
    use super::*;

    #[test]
    fn parse_warning_display_orphaned() {
        let w = ParseWarning::OrphanedMetadata {
            line_number: 5,
            content: "# 2026-01-01 \u{2014} test".into(),
        };
        let msg = w.to_string();
        assert!(msg.contains("line 5"));
        assert!(msg.contains("orphaned"));
    }

    #[test]
    fn parse_warning_display_invalid_date() {
        let w = ParseWarning::InvalidDate {
            line_number: 3,
            date_str: "not-a-date".into(),
        };
        let msg = w.to_string();
        assert!(msg.contains("line 3"));
        assert!(msg.contains("not-a-date"));
    }

    #[test]
    fn parse_warning_display_truncated() {
        let w = ParseWarning::DescriptionTruncated {
            line_number: 7,
            original_len: 6000,
        };
        let msg = w.to_string();
        assert!(msg.contains("line 7"));
        assert!(msg.contains("6000"));
    }

    #[test]
    fn alias_name_error_display() {
        let e = AliasNameError {
            reason: "empty name".into(),
        };
        assert_eq!(e.to_string(), "invalid alias name: empty name");
    }

    #[test]
    fn alias_name_error_is_std_error() {
        let e = AliasNameError {
            reason: "test".into(),
        };
        let _: &dyn std::error::Error = &e;
    }
}
