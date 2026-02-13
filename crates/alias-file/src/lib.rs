//! Alias file parsing, writing, canonicalization, and fingerprinting.
//!
//! Metadata serialization (comment lines with date and description).
//! Pure data manipulation, no I/O dependencies.

pub mod error;
pub mod fingerprint;
mod normalize;
pub mod parse;
mod serialize;
pub mod types;
pub mod validate;

// Re-export the primary public API at crate root.
pub use error::{AliasNameError, ParseWarning};
pub use fingerprint::fingerprint;
pub use parse::parse;
pub use types::{AliasEntry, AliasFile, FileEntry, MAX_DESCRIPTION_CHARS, METADATA_SEPARATOR};
pub use validate::validate_alias_name;

#[cfg(feature = "test-support")]
pub mod test_fixtures;
