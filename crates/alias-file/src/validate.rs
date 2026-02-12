//! RFC 5321 dot-string alias name validation.

use crate::error::AliasNameError;

/// Characters allowed in an atom of a dot-string local-part (RFC 5321).
/// Letters and digits are checked separately; these are the special characters.
const ATOM_SPECIALS: &[u8] = b"!#$%&'*+-/=?^_`{|}~";

/// Validate an alias name as an RFC 5321 dot-string local-part.
///
/// A dot-string is one or more atoms separated by dots. Each atom consists
/// of ASCII letters, digits, and the characters ``!#$%&'*+-/=?^_`{|}~``.
///
/// Returns the lowercased name on success. Postfix lowercases alias lookups,
/// so we normalize at validation time.
pub fn validate_alias_name(name: &str) -> Result<String, AliasNameError> {
    if name.is_empty() {
        return Err(AliasNameError {
            reason: "alias name must not be empty".into(),
        });
    }

    // Must be pure ASCII
    if !name.is_ascii() {
        return Err(AliasNameError {
            reason: "alias name must be ASCII".into(),
        });
    }

    let bytes = name.as_bytes();

    // Must not start or end with a dot
    if bytes.first() == Some(&b'.') {
        return Err(AliasNameError {
            reason: "alias name must not start with a dot".into(),
        });
    }
    if bytes.last() == Some(&b'.') {
        return Err(AliasNameError {
            reason: "alias name must not end with a dot".into(),
        });
    }

    let mut prev_dot = false;
    for &b in bytes {
        if b == b'.' {
            if prev_dot {
                return Err(AliasNameError {
                    reason: "alias name must not contain consecutive dots".into(),
                });
            }
            prev_dot = true;
            continue;
        }
        prev_dot = false;

        if b.is_ascii_alphanumeric() || ATOM_SPECIALS.contains(&b) {
            continue;
        }

        return Err(AliasNameError {
            reason: format!("invalid character '{}' in alias name", char::from(b)),
        });
    }

    Ok(name.to_lowercase())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "validate_tests.rs"]
mod tests;
