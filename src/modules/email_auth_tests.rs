#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn empty_sasl_user_is_unauthenticated() {
    let err = validate_pipe_auth("").unwrap_err();
    assert!(matches!(err, AuthError::Unauthenticated));
}

#[test]
fn authenticated_user_is_ok() {
    assert!(validate_pipe_auth("kentborg").is_ok());
}

#[test]
fn authenticated_user_with_domain_is_ok() {
    assert!(validate_pipe_auth("kent@example.com").is_ok());
}

#[test]
fn error_message_is_descriptive() {
    let unauth = AuthError::Unauthenticated;
    assert_eq!(unauth.to_string(), "unauthenticated submission");
}
