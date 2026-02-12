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
#[path = "email_auth_tests.rs"]
mod tests;
