#![allow(clippy::unwrap_used)]

use super::*;

// ── parse_alias_request tests ────────────────────────────────────

#[test]
fn parse_simple_text_plain() {
    let email = b"From: alice@example.com\r\n\
                   Subject: shop-widgetco\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Shopping account\r\n";

    let req = parse_alias_request(email).unwrap();
    assert_eq!(req.alias_name, "shop-widgetco");
    assert_eq!(req.description, "Shopping account");
}

#[test]
fn parse_strips_mbox_from_line() {
    let email = b"From alice@example.com Mon Jan  1 00:00:00 2024\r\n\
                   From: alice@example.com\r\n\
                   Subject: promo-gadgets\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Online store account\r\n";

    let req = parse_alias_request(email).unwrap();
    assert_eq!(req.alias_name, "promo-gadgets");
    assert_eq!(req.description, "Online store account");
}

#[test]
fn parse_multipart_alternative() {
    let email = b"From: alice@example.com\r\n\
                   Subject: bills-megabank\r\n\
                   Content-Type: multipart/alternative; boundary=boundary42\r\n\
                   \r\n\
                   --boundary42\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Banking alias\r\n\
                   --boundary42\r\n\
                   Content-Type: text/html\r\n\
                   \r\n\
                   <p>Banking alias</p>\r\n\
                   --boundary42--\r\n";

    let req = parse_alias_request(email).unwrap();
    assert_eq!(req.alias_name, "bills-megabank");
    assert_eq!(req.description, "Banking alias");
}

#[test]
fn parse_trailing_blank_lines_stripped() {
    let email = b"From: alice@example.com\r\n\
                   Subject: misc-testing\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Description text\r\n\
                   \r\n\
                   \r\n\
                   \r\n";

    let req = parse_alias_request(email).unwrap();
    assert_eq!(req.description, "Description text");
}

#[test]
fn parse_missing_subject() {
    let email = b"From: alice@example.com\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Some body\r\n";

    let err = parse_alias_request(email).unwrap_err();
    assert!(matches!(err, EmailError::MissingSubject));
}

#[test]
fn parse_empty_subject() {
    let email = b"From: alice@example.com\r\n\
                   Subject:   \r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   Some body\r\n";

    let err = parse_alias_request(email).unwrap_err();
    // mail-parser treats whitespace-only subjects as absent (None),
    // so either MissingSubject or EmptySubject is acceptable.
    assert!(
        matches!(err, EmailError::EmptySubject | EmailError::MissingSubject),
        "expected EmptySubject or MissingSubject, got: {err}"
    );
}

#[test]
fn parse_empty_body() {
    let email = b"From: alice@example.com\r\n\
                   Subject: misc-testing\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n";

    let err = parse_alias_request(email).unwrap_err();
    assert!(
        matches!(err, EmailError::EmptyBody | EmailError::NoTextPlain),
        "expected EmptyBody or NoTextPlain, got: {err}"
    );
}

#[test]
fn parse_multi_line_body_rejected() {
    let email = b"From: alice@example.com\r\n\
                   Subject: misc-testing\r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   First line\r\n\
                   Second line\r\n";

    let err = parse_alias_request(email).unwrap_err();
    assert!(matches!(err, EmailError::MultipleLines));
}

#[test]
fn parse_subject_whitespace_trimmed() {
    let email = b"From: alice@example.com\r\n\
                   Subject:   padded-name   \r\n\
                   Content-Type: text/plain\r\n\
                   \r\n\
                   A description\r\n";

    let req = parse_alias_request(email).unwrap();
    assert_eq!(req.alias_name, "padded-name");
}

// ── compose tests ────────────────────────────────────────────────

#[test]
fn compose_confirmation_has_correct_headers() {
    let msg = compose_confirmation("shop-widgetco", "example.com", "Shopping");

    assert!(msg.contains("To: shop-widgetco@example.com"));
    assert!(msg.contains("From: postmaster@example.com"));
    assert!(msg.contains("Subject: New E-mail Alias Created"));
    assert!(msg.contains("shop-widgetco@example.com"));
    assert!(msg.contains("Shopping"));
}

#[test]
fn compose_error_has_correct_headers() {
    let msg = compose_error(
        "alice@example.com",
        "example.com",
        "alias already exists",
        None,
    );

    assert!(msg.contains("To: alice@example.com"));
    assert!(msg.contains("From: postmaster@example.com"));
    assert!(msg.contains("Subject: Error Creating E-mail Alias"));
    assert!(msg.contains("alias already exists"));
    assert!(msg.contains("makeaddress@example.com"));
}

#[test]
fn compose_error_includes_truncated_original() {
    let original = b"From: alice@example.com\r\nSubject: test\r\n\r\nbody";
    let msg = compose_error(
        "alice@example.com",
        "example.com",
        "bad format",
        Some(original),
    );

    assert!(msg.contains("Original message (truncated)"));
    assert!(msg.contains("Subject: test"));
}

#[test]
fn compose_error_truncates_long_original() {
    let original = vec![b'X'; 1000];
    let msg = compose_error("alice@example.com", "example.com", "error", Some(&original));

    // The truncated original should be much shorter than 1000 chars.
    assert!(msg.len() < 1000);
}

// ── helper tests ─────────────────────────────────────────────────

#[test]
fn strip_mbox_from_line_when_present() {
    let data = b"From alice@example.com Mon Jan 1 00:00:00 2024\nSubject: test\n\nbody\n";
    let stripped = strip_mbox_from_line(data);
    assert!(stripped.starts_with(b"Subject:"));
}

#[test]
fn strip_mbox_from_line_when_absent() {
    let data = b"Subject: test\n\nbody\n";
    let stripped = strip_mbox_from_line(data);
    assert_eq!(stripped, data);
}

#[test]
fn error_messages_are_descriptive() {
    assert_eq!(
        EmailError::MissingSubject.to_string(),
        "e-mail has no Subject header"
    );
    assert_eq!(
        EmailError::EmptySubject.to_string(),
        "Subject header is empty"
    );
    assert_eq!(EmailError::EmptyBody.to_string(), "e-mail body is empty");
    assert_eq!(
        EmailError::MultipleLines.to_string(),
        "e-mail body contains multiple lines (expected exactly one)"
    );
}
