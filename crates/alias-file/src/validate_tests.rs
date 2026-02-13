#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn valid_simple() {
    assert_eq!(validate_alias_name("foo").as_deref(), Ok("foo"));
}

#[test]
fn valid_with_hyphens() {
    assert_eq!(validate_alias_name("foo-bar").as_deref(), Ok("foo-bar"));
}

#[test]
fn valid_with_dots() {
    assert_eq!(validate_alias_name("jane.doe").as_deref(), Ok("jane.doe"));
}

#[test]
fn valid_single_char() {
    assert_eq!(validate_alias_name("a").as_deref(), Ok("a"));
}

#[test]
fn valid_rfc5321_specials() {
    // All the special characters from the RFC
    assert!(validate_alias_name("a!b#c$d%e&f").is_ok());
    assert!(validate_alias_name("a'b*c+d-e/f").is_ok());
    assert!(validate_alias_name("a=b?c^d_e`f").is_ok());
    assert!(validate_alias_name("a{b|c}d~e").is_ok());
}

#[test]
fn valid_digits() {
    assert_eq!(validate_alias_name("user123").as_deref(), Ok("user123"));
}

#[test]
fn returns_lowercased() {
    assert_eq!(
        validate_alias_name("Mixed-Case").as_deref(),
        Ok("mixed-case")
    );
    assert_eq!(validate_alias_name("ABC").as_deref(), Ok("abc"));
}

#[test]
fn invalid_empty() {
    let err = validate_alias_name("").unwrap_err();
    assert!(err.reason.contains("empty"));
}

#[test]
fn invalid_space() {
    let err = validate_alias_name("foo bar").unwrap_err();
    assert!(err.reason.contains("invalid character"));
}

#[test]
fn invalid_at_sign() {
    let err = validate_alias_name("foo@bar").unwrap_err();
    assert!(err.reason.contains("invalid character"));
    assert!(err.reason.contains('@'));
}

#[test]
fn invalid_double_quote() {
    let err = validate_alias_name("\"quoted\"").unwrap_err();
    assert!(err.reason.contains("invalid character"));
}

#[test]
fn invalid_leading_dot() {
    let err = validate_alias_name(".foo").unwrap_err();
    assert!(err.reason.contains("start with a dot"));
}

#[test]
fn invalid_trailing_dot() {
    let err = validate_alias_name("foo.").unwrap_err();
    assert!(err.reason.contains("end with a dot"));
}

#[test]
fn invalid_consecutive_dots() {
    let err = validate_alias_name("foo..bar").unwrap_err();
    assert!(err.reason.contains("consecutive dots"));
}

#[test]
fn invalid_non_ascii() {
    let err = validate_alias_name("caf\u{00e9}").unwrap_err();
    assert!(err.reason.contains("ASCII"));
}
