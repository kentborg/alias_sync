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
