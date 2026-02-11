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
mod tests {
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
        assert_eq!(validate_alias_name("kent.borg").as_deref(), Ok("kent.borg"));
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
        assert_eq!(validate_alias_name("Kent-Foo").as_deref(), Ok("kent-foo"));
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
}
