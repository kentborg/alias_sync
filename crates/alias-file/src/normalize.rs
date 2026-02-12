//! Target classification and normalization for alias lines.
//!
//! Sorts RHS targets by kind (addresses, files, commands, includes)
//! and alphabetically within each kind. Formats normalized alias lines.

/// Classification of an alias target (RHS of a Postfix alias line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TargetKind {
    /// A local username or e-mail address.
    Address,
    /// A file path (starts with `/`).
    File,
    /// A command (starts with `|`).
    Command,
    /// An include file (starts with `:include:`).
    Include,
}

/// Classify a single target string.
pub(crate) fn classify_target(target: &str) -> TargetKind {
    if target.starts_with('/') {
        TargetKind::File
    } else if target.starts_with('|') {
        TargetKind::Command
    } else if target.starts_with(":include:") {
        TargetKind::Include
    } else {
        TargetKind::Address
    }
}

/// Sort targets by kind then alphabetically within each kind.
pub(crate) fn sort_targets(targets: &[String]) -> Vec<String> {
    let mut sorted: Vec<_> = targets.to_vec();
    sorted.sort_by(|a, b| {
        let ka = classify_target(a);
        let kb = classify_target(b);
        ka.cmp(&kb).then_with(|| a.cmp(b))
    });
    sorted
}

/// Format a normalized alias line: `"name: target1, target2"`.
pub(crate) fn format_alias_line(name: &str, targets: &[String]) -> String {
    let sorted = sort_targets(targets);
    format!("{}: {}", name, sorted.join(", "))
}

#[cfg(test)]
#[path = "normalize_tests.rs"]
mod tests;
