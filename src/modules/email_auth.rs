//! SASL validation: verify the submission is authenticated.
//!
//! Used by the pipe subcommand to verify that incoming alias-creation
//! e-mails come from an authenticated user (non-empty SASL username).

/// Errors from SASL authentication validation.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    /// The SASL username was empty, meaning the submission was unauthenticated.
    /// Caller should silently drop (exit 0) to prevent backscatter.
    #[error("unauthenticated submission")]
    Unauthenticated,
}

/// Validate that a pipe submission is authenticated.
///
/// - Empty `sasl_user` → [`AuthError::Unauthenticated`]
/// - Non-empty → Ok (any authenticated user may create aliases)
pub fn validate_pipe_auth(sasl_user: &str) -> Result<(), AuthError> {
    if sasl_user.is_empty() {
        return Err(AuthError::Unauthenticated);
    }

    Ok(())
}

#[cfg(test)]
#[path = "email_auth_tests.rs"]
mod tests;
