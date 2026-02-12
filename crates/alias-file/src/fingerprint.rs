//! SHA-256 fingerprinting for alias file content.

use sha2::{Digest, Sha256};

/// Compute the SHA-256 fingerprint of `data` as a lowercase hex string.
pub fn fingerprint(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
