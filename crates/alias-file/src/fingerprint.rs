//! SHA-256 fingerprinting for alias file content.

use sha2::{Digest, Sha256};

/// Compute the SHA-256 fingerprint of `data` as a lowercase hex string.
pub fn fingerprint(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_empty() {
        // Well-known SHA-256 of empty input
        assert_eq!(
            fingerprint(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn sha256_hello() {
        // Well-known SHA-256 of "hello"
        assert_eq!(
            fingerprint(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn same_content_same_fingerprint() {
        let data = b"some alias file content\n";
        assert_eq!(fingerprint(data), fingerprint(data));
    }

    #[test]
    fn different_content_different_fingerprint() {
        assert_ne!(fingerprint(b"aaa"), fingerprint(b"bbb"));
    }
}
