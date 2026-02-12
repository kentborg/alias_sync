#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn empty_sasl_user_is_unauthenticated() {
    let err = validate_pipe_auth("", "kent@example.com").unwrap_err();
    assert!(matches!(err, AuthError::Unauthenticated));
}

#[test]
fn matching_user_and_destination() {
    assert!(validate_pipe_auth("kent@example.com", "kent@example.com").is_ok());
}

#[test]
fn case_insensitive_match() {
    assert!(validate_pipe_auth("Kent@Example.COM", "kent@example.com").is_ok());
}

#[test]
fn mismatched_user_and_destination() {
    let err = validate_pipe_auth("kent@example.com", "alice@example.com").unwrap_err();
    match err {
        AuthError::DestinationMismatch {
            ref sasl_user,
            ref destination,
        } => {
            assert_eq!(sasl_user, "kent@example.com");
            assert_eq!(destination, "alice@example.com");
        }
        _ => panic!("expected DestinationMismatch, got: {err}"),
    }
}

#[test]
fn error_messages_are_descriptive() {
    let unauth = AuthError::Unauthenticated;
    assert_eq!(unauth.to_string(), "unauthenticated submission");

    let mismatch = AuthError::DestinationMismatch {
        sasl_user: "a".into(),
        destination: "b".into(),
    };
    let msg = mismatch.to_string();
    assert!(msg.contains("a"));
    assert!(msg.contains("b"));
}
