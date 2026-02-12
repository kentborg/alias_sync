//! SASL validation: authentication present, destination matches caller.
//!
//! Used by the pipe subcommand to verify that incoming alias-creation
//! e-mails come from an authenticated user and that the alias destination
//! matches the authenticated identity.

/// Errors from SASL authentication validation.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// The SASL username was empty, meaning the submission was unauthenticated.
    /// Caller should silently drop (exit 0) to prevent backscatter.
    #[error("unauthenticated submission")]
    Unauthenticated,

    /// The alias destination does not match the authenticated user.
    /// Caller should exit with EX_NOPERM (77).
    #[error("destination '{destination}' does not match user '{sasl_user}'")]
    DestinationMismatch {
        sasl_user: String,
        destination: String,
    },
}

/// Validate that a pipe submission is authenticated and that the
/// destination matches the authenticated user.
///
/// - Empty `sasl_user` → [`AuthError::Unauthenticated`]
/// - Mismatch (case-insensitive) → [`AuthError::DestinationMismatch`]
pub fn validate_pipe_auth(sasl_user: &str, destination: &str) -> Result<(), AuthError> {
    if sasl_user.is_empty() {
        return Err(AuthError::Unauthenticated);
    }

    if !sasl_user.eq_ignore_ascii_case(destination) {
        return Err(AuthError::DestinationMismatch {
            sasl_user: sasl_user.to_string(),
            destination: destination.to_string(),
        });
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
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
}
