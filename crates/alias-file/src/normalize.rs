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
mod tests {
    use super::*;

    #[test]
    fn classify_address() {
        assert_eq!(classify_target("kentborg"), TargetKind::Address);
        assert_eq!(classify_target("user@example.com"), TargetKind::Address);
    }

    #[test]
    fn classify_file() {
        assert_eq!(classify_target("/var/mail/box"), TargetKind::File);
    }

    #[test]
    fn classify_command() {
        assert_eq!(classify_target("|/usr/bin/procmail"), TargetKind::Command);
    }

    #[test]
    fn classify_include() {
        assert_eq!(
            classify_target(":include:/etc/aliases.list"),
            TargetKind::Include
        );
    }

    #[test]
    fn sort_by_kind_then_alpha() {
        let targets: Vec<String> = vec![
            "|cmd-b".into(),
            "alice".into(),
            "/var/file-a".into(),
            ":include:/list".into(),
            "bob".into(),
            "/var/file-b".into(),
            "|cmd-a".into(),
        ];
        let sorted = sort_targets(&targets);
        assert_eq!(
            sorted,
            vec![
                "alice",
                "bob",
                "/var/file-a",
                "/var/file-b",
                "|cmd-a",
                "|cmd-b",
                ":include:/list",
            ]
        );
    }

    #[test]
    fn sort_single_target() {
        let targets = vec!["kentborg".into()];
        assert_eq!(sort_targets(&targets), vec!["kentborg"]);
    }

    #[test]
    fn sort_empty() {
        let targets: Vec<String> = vec![];
        assert!(sort_targets(&targets).is_empty());
    }

    #[test]
    fn format_single_target() {
        let targets = vec!["kentborg".into()];
        assert_eq!(
            format_alias_line("my-alias", &targets),
            "my-alias: kentborg"
        );
    }

    #[test]
    fn format_multiple_targets_sorted() {
        let targets = vec!["bob".into(), "alice".into()];
        assert_eq!(format_alias_line("list", &targets), "list: alice, bob");
    }

    #[test]
    fn format_mixed_kinds() {
        let targets = vec![
            "|/usr/bin/filter".into(),
            "kentborg".into(),
            "/var/spool/mail".into(),
        ];
        assert_eq!(
            format_alias_line("complex", &targets),
            "complex: kentborg, /var/spool/mail, |/usr/bin/filter"
        );
    }
}
