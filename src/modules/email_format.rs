//! Parsing incoming alias-creation e-mails and composing replies.
//!
//! The pipe subcommand reads an e-mail from stdin and calls
//! [`parse_alias_request`] to extract the alias name (from Subject)
//! and description (from body). On success or failure, the caller
//! uses [`compose_confirmation`] or [`compose_error`] to build
//! reply messages, then passes them to `postfix::send_mail()`.

use mail_parser::MessageParser;

use super::constants::ADMIN_ADDRESS;

/// A parsed alias-creation request extracted from an incoming e-mail.
#[derive(Debug, Clone)]
pub struct AliasRequest {
    /// The requested alias name (left-hand side), from the Subject header.
    pub alias_name: String,
    /// The description text, from the body (single non-empty line).
    pub description: String,
}

/// Errors from e-mail parsing.
#[derive(Debug, thiserror::Error)]
pub enum EmailError {
    #[error("e-mail has no Subject header")]
    MissingSubject,

    #[error("Subject header is empty")]
    EmptySubject,

    #[error("no text/plain body part found")]
    NoTextPlain,

    #[error("e-mail body is empty")]
    EmptyBody,

    #[error("e-mail body contains multiple lines (expected exactly one)")]
    MultipleLines,

    #[error("failed to parse e-mail: {0}")]
    ParseError(String),
}

/// Parse an incoming alias-creation e-mail.
///
/// Expects:
/// - **Subject**: the alias name (left-hand side)
/// - **Body**: a single non-empty line containing the description
///
/// The raw bytes may include a leading `"From "` mbox line (Postfix
/// `flags=F`), which is stripped before parsing.
///
/// Alias name validation (valid characters, length) is NOT done here;
/// that is the alias-file crate's responsibility.
pub fn parse_alias_request(email_bytes: &[u8]) -> Result<AliasRequest, EmailError> {
    // Strip the mbox "From " line if present.
    let email_data = strip_mbox_from_line(email_bytes);

    let message = MessageParser::default()
        .parse(email_data)
        .ok_or_else(|| EmailError::ParseError("mail-parser could not parse the message".into()))?;

    // Extract alias name from Subject.
    let subject = message.subject().ok_or(EmailError::MissingSubject)?;
    let alias_name = subject.trim().to_string();
    if alias_name.is_empty() {
        return Err(EmailError::EmptySubject);
    }

    // Extract description from the first text/plain body part.
    let body_cow = message.body_text(0).ok_or(EmailError::NoTextPlain)?;

    // Normalize CRLF to LF, strip trailing blank lines.
    let body = body_cow.replace("\r\n", "\n");
    let body = body.trim_end();
    if body.is_empty() {
        return Err(EmailError::EmptyBody);
    }

    // Enforce single non-empty line.
    let mut lines = body.lines().filter(|l| !l.trim().is_empty());
    let first_line = lines
        .next()
        .ok_or(EmailError::EmptyBody)?
        .trim()
        .to_string();

    if lines.next().is_some() {
        return Err(EmailError::MultipleLines);
    }

    Ok(AliasRequest {
        alias_name,
        description: first_line,
    })
}

/// Compose a confirmation e-mail for a newly created alias.
///
/// Sent to `alias_name@domain` (testing the new alias end-to-end).
pub fn compose_confirmation(alias_name: &str, domain: &str, description: &str) -> String {
    format!(
        "To: {alias_name}@{domain}\r\n\
         From: {admin}@{domain}\r\n\
         Subject: New E-mail Alias Created\r\n\
         \r\n\
         A new e-mail alias has been created.\r\n\
         \r\n\
         Alias: {alias_name}@{domain}\r\n\
         Description: {description}\r\n",
        admin = ADMIN_ADDRESS,
    )
}

/// Compose an error notification e-mail.
///
/// Sent to the original sender to explain why alias creation failed.
/// Optionally includes a truncated copy of the original e-mail.
pub fn compose_error(
    recipient: &str,
    domain: &str,
    error_message: &str,
    original_email: Option<&[u8]>,
) -> String {
    let mut msg = format!(
        "To: {recipient}\r\n\
         From: {admin}@{domain}\r\n\
         Subject: Error Creating E-mail Alias\r\n\
         \r\n\
         Your request to create a new e-mail alias failed:\r\n\
         \r\n\
         {error_message}\r\n\
         \r\n\
         To create an alias, send an e-mail to makeaddress@{domain} with:\r\n\
         - Subject: the alias name (e.g., shop-widgetco)\r\n\
         - Body: a short description (one line)\r\n",
        admin = ADMIN_ADDRESS,
    );

    if let Some(original) = original_email {
        // Include a truncated excerpt of the original.
        let excerpt = String::from_utf8_lossy(truncate_bytes(original, 500));
        msg.push_str("\r\n--- Original message (truncated) ---\r\n");
        msg.push_str(&excerpt);
        msg.push_str("\r\n");
    }

    msg
}

// ── Internal helpers ─────────────────────────────────────────────────

/// Strip the mbox `"From "` line if present.
///
/// Postfix `flags=F` prepends a Unix mbox `From ` line. This is NOT
/// an RFC 5322 header, so we strip it before handing to mail-parser.
fn strip_mbox_from_line(data: &[u8]) -> &[u8] {
    if data.starts_with(b"From ") {
        // Find the first newline and skip past it.
        data.iter()
            .position(|&b| b == b'\n')
            .and_then(|pos| data.get(pos + 1..))
            .unwrap_or(data)
    } else {
        data
    }
}

/// Truncate a byte slice to at most `max` bytes on a valid boundary.
fn truncate_bytes(data: &[u8], max: usize) -> &[u8] {
    if data.len() <= max {
        data
    } else {
        data.get(..max).unwrap_or(data)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "email_format_tests.rs"]
mod tests;
