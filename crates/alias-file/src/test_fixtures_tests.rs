use crate::test_fixtures::generate_test_alias_file;

#[test]
fn deterministic_output() {
    let a = generate_test_alias_file(42);
    let b = generate_test_alias_file(42);
    assert_eq!(a, b, "Same seed must produce identical output");
}

#[test]
fn different_seeds_differ() {
    let a = generate_test_alias_file(42);
    let b = generate_test_alias_file(99);
    assert_ne!(a, b, "Different seeds should produce different output");
}

#[test]
fn output_size_approximately_15kib() {
    let output = generate_test_alias_file(42);
    let size = output.len();
    assert!(
        (12_000..=18_000).contains(&size),
        "Expected 12-18KiB, got {size} bytes"
    );
}

#[test]
fn round_trip_preserves_structure() {
    let original = generate_test_alias_file(42);
    let (parsed, warnings) = crate::parse::parse(&original);

    // No error-severity warnings (orphaned metadata would be fine but we
    // don't intentionally generate any).
    let error_warnings: Vec<_> = warnings
        .iter()
        .filter(|w| !matches!(w, crate::error::ParseWarning::OrphanedMetadata { .. }))
        .collect();
    assert!(
        error_warnings.is_empty(),
        "Unexpected parse warnings: {error_warnings:?}"
    );

    // Serialize and re-parse — the structure should be identical.
    let serialized = parsed.serialize();
    let (reparsed, rewarnings) = crate::parse::parse(&serialized);

    assert_eq!(
        parsed.entries.len(),
        reparsed.entries.len(),
        "Entry count should survive round-trip"
    );
    assert_eq!(
        parsed.alias_count(),
        reparsed.alias_count(),
        "Alias count should survive round-trip"
    );

    let rewarning_errors: Vec<_> = rewarnings
        .iter()
        .filter(|w| !matches!(w, crate::error::ParseWarning::OrphanedMetadata { .. }))
        .collect();
    assert!(
        rewarning_errors.is_empty(),
        "Round-trip re-parse warnings: {rewarning_errors:?}"
    );
}

#[test]
fn contains_conforming_and_legacy_entries() {
    let output = generate_test_alias_file(42);
    let (parsed, _) = crate::parse::parse(&output);

    let conforming = parsed
        .entries
        .iter()
        .filter(|e| matches!(e, crate::types::FileEntry::Conforming(_)))
        .count();
    let legacy = parsed
        .entries
        .iter()
        .filter(|e| matches!(e, crate::types::FileEntry::LegacyAlias { .. }))
        .count();

    assert!(
        (80..=110).contains(&conforming),
        "Expected 80-110 conforming, got {conforming}"
    );
    assert!(
        (15..=25).contains(&legacy),
        "Expected 15-25 legacy, got {legacy}"
    );
}

#[test]
fn alias_count_matches() {
    let output = generate_test_alias_file(42);
    let (parsed, _) = crate::parse::parse(&output);

    let total_aliases = parsed.alias_count();
    assert!(
        (95..=135).contains(&total_aliases),
        "Expected 95-135 total aliases, got {total_aliases}"
    );
}

#[test]
fn find_entry_works_on_generated_data() {
    let output = generate_test_alias_file(42);
    let (parsed, _) = crate::parse::parse(&output);

    // Every conforming and legacy entry should be findable.
    for entry in &parsed.entries {
        match entry {
            crate::types::FileEntry::Conforming(a) => {
                assert!(
                    parsed.find_entry(&a.alias).is_some(),
                    "Should find conforming alias '{}'",
                    a.alias
                );
            }
            crate::types::FileEntry::LegacyAlias { alias, .. } => {
                assert!(
                    parsed.find_entry(alias).is_some(),
                    "Should find legacy alias '{alias}'"
                );
            }
            crate::types::FileEntry::Other(_) => {}
        }
    }
}

#[test]
fn fingerprint_is_stable() {
    let output = generate_test_alias_file(42);
    let (parsed, _) = crate::parse::parse(&output);
    let serialized = parsed.serialize();
    let fp1 = crate::fingerprint::fingerprint(serialized.as_bytes());
    let fp2 = crate::fingerprint::fingerprint(serialized.as_bytes());
    assert_eq!(fp1, fp2, "Fingerprint should be deterministic");
}

#[test]
fn contains_special_characters_in_names() {
    let output = generate_test_alias_file(42);
    let (parsed, _) = crate::parse::parse(&output);

    let has_dot = parsed.entries.iter().any(|e| match e {
        crate::types::FileEntry::Conforming(a) => a.alias.contains('.'),
        crate::types::FileEntry::LegacyAlias { alias, .. } => alias.contains('.'),
        _ => false,
    });
    let has_hyphen = parsed.entries.iter().any(|e| match e {
        crate::types::FileEntry::Conforming(a) => a.alias.contains('-'),
        crate::types::FileEntry::LegacyAlias { alias, .. } => alias.contains('-'),
        _ => false,
    });

    assert!(has_dot, "Should have at least one alias with a dot");
    assert!(has_hyphen, "Should have at least one alias with a hyphen");
}
