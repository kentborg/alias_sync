// Test fixtures for generating realistic alias file content.
//
// This module provides deterministic alias file generation for testing. All
// generation is seeded for reproducibility across test runs.

use chrono::NaiveDate;
use rand::Rng;
use rand::SeedableRng;
use rand::rngs::SmallRng;
use rand::seq::{IndexedRandom, SliceRandom};

use crate::types::{AliasEntry, AliasFile, FileEntry};

// Word pools for generating realistic descriptions.
static ADJECTIVES: &[&str] = &[
    "new",
    "test",
    "temporary",
    "important",
    "archived",
    "forwarding",
    "legacy",
    "primary",
    "backup",
    "automated",
    "manual",
    "shared",
    "team",
    "external",
    "internal",
];

static NOUNS: &[&str] = &[
    "account",
    "service",
    "newsletter",
    "support",
    "billing",
    "alert",
    "notification",
    "report",
    "distribution",
    "list",
    "address",
    "mailbox",
    "contact",
    "endpoint",
    "forwarding",
];

static ACTIONS: &[&str] = &[
    "for",
    "regarding",
    "about",
    "related to",
    "used by",
    "managed by",
    "serving",
    "handling",
    "processing",
];

// Domain pools for generating e-mail targets.
static DOMAINS: &[&str] = &[
    "example.com",
    "example.org",
    "company.org",
    "business.net",
    "enterprise.com",
    "mail.example.com",
    "dept.example.org",
    "external.net",
];

// Extra field value strings.
static EXTRA_FIELD_VALUES: &[&str] = &[
    "source=import",
    "source=manual",
    "priority=low",
    "priority=high",
    "migrated=2024-03-15",
    "migrated=2025-06-01",
    "reviewed=2025-12-31",
    "team=engineering",
    "team=operations",
    "category=automated",
];

// Stray comment lines that don't match metadata format.
static STRAY_COMMENTS: &[&str] = &[
    "# Imported from old system\n",
    "# Do not edit below this line\n",
    "# Historical aliases follow\n",
    "# ===========================\n",
    "# Legacy configuration\n",
    "# Migration date: 2023-11-20\n",
];

// Long description templates (~100-200 chars each).
static LONG_DESCRIPTIONS: &[&str] = &[
    "This alias was created to handle incoming requests from external partners and customers who need assistance with billing inquiries",
    "Automated forwarding address used by the monitoring system to send alerts and notifications to the operations team during business hours",
    "Legacy distribution list imported from the previous e-mail system that handles communication with all department members and external stakeholders",
    "Temporary forwarding address established during the migration period to ensure continuity of service while transitioning to new infrastructure",
    "Shared mailbox for the customer support team to manage incoming requests, track issues, and coordinate responses across multiple team members",
    "Historical alias maintained for backwards compatibility with external systems that reference this address in their automated reports",
];

// Base words and suffixes for alias name generation.
static BASE_WORDS: &[&str] = &[
    "admin", "support", "info", "sales", "billing", "john", "jane", "team", "dev", "ops", "help",
    "contact", "mail", "list", "notify", "alert", "test", "legacy", "old", "noreply",
];

static SUFFIXES: &[&str] = &["", "01", "02", "2023", "2024", "backup", "prod"];

static USERNAMES: &[&str] = &[
    "user", "admin", "info", "support", "sales", "john", "jane", "bob", "alice", "team", "dev",
    "ops", "notify", "alerts", "reports",
];

/// Generate a realistic test alias file (~15KiB) from a deterministic seed.
///
/// The generated file contains a mix of:
/// - Conforming entries with metadata (40-60 entries)
/// - Legacy entries without metadata (10-15 entries)
/// - Stray comment lines (5 entries)
/// - Random blank lines interspersed
/// - Varied dates, descriptions, and target counts
/// - Special characters in alias names (dots, hyphens, plus, underscore)
///
/// All generation is deterministic based on the seed, ensuring reproducible
/// test data across runs.
pub fn generate_test_alias_file(seed: u64) -> String {
    let mut rng = SmallRng::seed_from_u64(seed);
    let mut file = AliasFile::new_with_header("alias_sync");

    // Track used names to avoid duplicates.
    let mut used_names = std::collections::HashSet::new();

    // Generate conforming entries (80-110) — enough to reach ~15KiB.
    let conforming_count = rng.random_range(80..=110);
    let mut all_entries = Vec::new();
    for _ in 0..conforming_count {
        all_entries.push(generate_conforming_entry(&mut rng, &mut used_names));
    }

    // Generate legacy entries (15-25).
    let legacy_count = rng.random_range(15..=25);
    for _ in 0..legacy_count {
        all_entries.push(generate_legacy_entry(&mut rng, &mut used_names));
    }

    // Generate stray comment entries (5).
    for _ in 0..5 {
        let comment = STRAY_COMMENTS
            .choose(&mut rng)
            .copied()
            .unwrap_or("# Comment\n");
        all_entries.push(FileEntry::Other(comment.to_string()));
    }

    // Shuffle for realistic interspersed ordering.
    all_entries.shuffle(&mut rng);

    // Add entries to file, occasionally inserting blank lines.
    for entry in all_entries {
        file.entries.push(entry);

        // 30% chance of extra blank line after entry.
        if rng.random_bool(0.3) {
            file.entries.push(FileEntry::Other("\n".to_string()));
        }
    }

    file.serialize()
}

/// Generate a unique alias name, adding it to the used set.
fn generate_unique_name(
    rng: &mut SmallRng,
    used: &mut std::collections::HashSet<String>,
) -> String {
    // Try up to 100 times, then fall back to numbered name.
    for _ in 0..100 {
        let name = generate_alias_name(rng);
        if used.insert(name.clone()) {
            return name;
        }
    }
    // Fallback: use a sequential name.
    let n = used.len();
    let name = format!("generated-alias-{n}");
    used.insert(name.clone());
    name
}

/// Generate a single conforming entry with metadata.
fn generate_conforming_entry(
    rng: &mut SmallRng,
    used: &mut std::collections::HashSet<String>,
) -> FileEntry {
    let alias = generate_unique_name(rng, used);
    let date = generate_random_date(rng);
    let description = generate_description(rng);
    let targets = generate_targets(rng);

    // 15% chance of extra fields.
    let extra_fields = if rng.random_bool(0.15) {
        Some(
            EXTRA_FIELD_VALUES
                .choose(rng)
                .copied()
                .unwrap_or("source=import")
                .to_string(),
        )
    } else {
        None
    };

    FileEntry::Conforming(AliasEntry {
        date,
        description,
        alias,
        targets,
        extra_fields,
    })
}

/// Generate a legacy alias entry (no metadata).
fn generate_legacy_entry(
    rng: &mut SmallRng,
    used: &mut std::collections::HashSet<String>,
) -> FileEntry {
    let alias = generate_unique_name(rng, used);
    let targets = generate_targets(rng);

    // Build the raw line as Postfix would write it.
    let raw = format!("{}: {}", alias, targets.join(", "));

    FileEntry::LegacyAlias {
        alias,
        targets,
        raw,
    }
}

/// Generate a valid alias name with occasional special characters.
fn generate_alias_name(rng: &mut SmallRng) -> String {
    let base = BASE_WORDS.choose(rng).copied().unwrap_or("alias");
    let suffix = SUFFIXES.choose(rng).copied().unwrap_or("");

    if suffix.is_empty() {
        return base.to_string();
    }

    // Choose a separator style.
    let separator = match rng.random_range(0u8..4) {
        0 => ".",
        1 => "-",
        2 => "+",
        _ => "_",
    };
    format!("{base}{separator}{suffix}")
}

/// Generate a random date between 2020-01-01 and 2026-01-31.
fn generate_random_date(rng: &mut SmallRng) -> NaiveDate {
    let year = rng.random_range(2020..=2026);
    let month = if year == 2026 {
        1
    } else {
        rng.random_range(1..=12)
    };
    let day = rng.random_range(1..=28); // Safe for all months.
    // These ranges always produce valid dates.
    NaiveDate::from_ymd_opt(year, month, day)
        .unwrap_or(NaiveDate::from_ymd_opt(2025, 1, 1).unwrap_or_default())
}

/// Generate a description (short or occasionally long).
fn generate_description(rng: &mut SmallRng) -> String {
    if rng.random_bool(0.1) {
        LONG_DESCRIPTIONS
            .choose(rng)
            .copied()
            .unwrap_or("Long description unavailable")
            .to_string()
    } else {
        generate_short_description(rng)
    }
}

/// Generate a short description (2-5 words).
fn generate_short_description(rng: &mut SmallRng) -> String {
    let word_count = rng.random_range(2..=5);
    let mut words = Vec::new();

    // Start with optional adjective.
    if rng.random_bool(0.5)
        && let Some(adj) = ADJECTIVES.choose(rng)
    {
        words.push(*adj);
    }

    // Add a noun.
    if let Some(noun) = NOUNS.choose(rng) {
        words.push(*noun);
    }

    // Pad to target word count.
    while words.len() < word_count {
        if let Some(action) = ACTIONS.choose(rng) {
            words.push(*action);
        }
        if words.len() < word_count
            && let Some(noun) = NOUNS.choose(rng)
        {
            words.push(*noun);
        }
    }

    capitalize_first(&words.join(" "))
}

/// Generate 1-8 e-mail targets (occasionally include file or command targets).
fn generate_targets(rng: &mut SmallRng) -> Vec<String> {
    // Most entries have 1-4 targets, ~10% have 5-8.
    let max_targets = if rng.random_bool(0.1) {
        rng.random_range(5..=8)
    } else {
        rng.random_range(1..=4)
    };
    let target_count = rng.random_range(1..=max_targets);
    let mut targets = Vec::new();

    for _ in 0..target_count {
        // 2% chance of special target (file or command).
        if rng.random_bool(0.02) {
            let special: &[&str] = &["/dev/null", "|/usr/bin/procmail"];
            if let Some(target) = special.choose(rng) {
                targets.push(target.to_string());
                continue;
            }
        }

        let username = generate_username(rng);
        let domain = DOMAINS.choose(rng).copied().unwrap_or("example.com");
        targets.push(format!("{username}@{domain}"));
    }

    targets
}

/// Generate a username for e-mail targets.
fn generate_username(rng: &mut SmallRng) -> String {
    let name = USERNAMES.choose(rng).copied().unwrap_or("user");

    if rng.random_bool(0.3) {
        let num = rng.random_range(1..=99);
        format!("{name}{num}")
    } else {
        name.to_string()
    }
}

/// Capitalize the first character of a string.
fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

#[cfg(test)]
#[path = "test_fixtures_tests.rs"]
mod tests;
