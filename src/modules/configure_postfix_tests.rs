#![allow(clippy::unwrap_used)]

use super::*;

// ── filter_domains ───────────────────────────────────────────────────

#[test]
fn test_filter_domains_basic() {
    let result = filter_domains(
        "mail.example.com, example.com, localhost",
        "mail.example.com",
    );
    assert_eq!(result, vec!["example.com"]);
}

#[test]
fn test_filter_domains_excludes_myhostname() {
    let result = filter_domains("example.com, other.org", "example.com");
    assert_eq!(result, vec!["other.org"]);
}

#[test]
fn test_filter_domains_excludes_bare_hostnames() {
    let result = filter_domains("mail, example.com, myhost", "mail.example.com");
    assert_eq!(result, vec!["example.com"]);
}

#[test]
fn test_filter_domains_excludes_dollar_variables() {
    let result = filter_domains("$myhostname, example.com, $mydomain", "mail.example.com");
    assert_eq!(result, vec!["example.com"]);
}

#[test]
fn test_filter_domains_deduplicates() {
    let result = filter_domains("example.com, Example.COM, other.org", "mail.example.com");
    assert_eq!(result, vec!["example.com", "other.org"]);
}

#[test]
fn test_filter_domains_empty_input() {
    let result = filter_domains("", "mail.example.com");
    assert!(result.is_empty());
}

#[test]
fn test_filter_domains_all_excluded() {
    let result = filter_domains(
        "localhost, mail.example.com, $myhostname",
        "mail.example.com",
    );
    assert!(result.is_empty());
}

#[test]
fn test_filter_domains_myhostname_case_insensitive() {
    let result = filter_domains("Example.Com, other.org", "example.com");
    assert_eq!(result, vec!["other.org"]);
}

#[test]
fn test_filter_domains_whitespace_separated() {
    let result = filter_domains("localhost example.com other.org", "mail.example.com");
    assert_eq!(result, vec!["example.com", "other.org"]);
}

#[test]
fn test_filter_domains_mixed_comma_and_whitespace() {
    let result = filter_domains(
        "mail.example.com, localhost example.com other.org, extra.net",
        "mail.example.com",
    );
    assert_eq!(result, vec!["example.com", "other.org", "extra.net"]);
}

#[test]
fn test_filter_domains_excludes_localhost_variants() {
    let result = filter_domains(
        "localhost, localhost.localdomain, localhost.example.com, example.com",
        "mail.example.com",
    );
    assert_eq!(result, vec!["example.com"]);
}

#[test]
fn test_filter_domains_excludes_subdomains() {
    let result = filter_domains(
        "example.com, mx1.other.net, mx2.other.net, other.net",
        "mail.example.com",
    );
    assert_eq!(result, vec!["example.com", "other.net"]);
}

#[test]
fn test_filter_domains_realistic_mydestination() {
    // Mixed commas/spaces, localhost variants, subdomains, bare hostnames.
    let result = filter_domains(
        "acme.org, localhost.localdomain, localhost widgets.net gadgets.com, \
         rockets.com, dev.acme.org, mail.acme.org, staging.acme.org, \
         localhost.acme.org, sprockets.com",
        "mail.acme.org",
    );
    assert_eq!(
        result,
        vec![
            "acme.org",
            "widgets.net",
            "gadgets.com",
            "rockets.com",
            "sprockets.com",
        ]
    );
}

// ── generate_transport_block ─────────────────────────────────────────

#[test]
fn test_generate_transport_block() {
    let domains = vec!["example.com".to_string(), "other.org".to_string()];
    let block = generate_transport_block(&domains);

    assert!(block.starts_with(BLOCK_START));
    assert!(block.contains("makeaddress@example.com    alias_handler:"));
    assert!(block.contains("makeaddress@other.org    alias_handler:"));
    assert!(block.ends_with(&format!("{BLOCK_END}\n")));
}

#[test]
fn test_generate_transport_block_empty() {
    let domains: Vec<String> = vec![];
    let block = generate_transport_block(&domains);

    assert!(block.contains(BLOCK_START));
    assert!(block.contains(BLOCK_END));
    // Just markers, no entries.
    let lines: Vec<&str> = block.lines().collect();
    assert_eq!(lines.len(), 2);
}

// ── needs_entry / add_entry / remove_entry ───────────────────────────

#[test]
fn test_needs_entry_not_present() {
    assert!(needs_entry(
        "hash:/etc/aliases",
        "hash:/var/lib/alias_sync/auto_aliases"
    ));
}

#[test]
fn test_needs_entry_already_present() {
    assert!(!needs_entry(
        "hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases",
        "hash:/var/lib/alias_sync/auto_aliases"
    ));
}

#[test]
fn test_needs_entry_empty() {
    assert!(needs_entry("", "hash:/var/lib/alias_sync/auto_aliases"));
}

#[test]
fn test_add_entry_to_existing() {
    let result = add_entry("hash:/etc/aliases", "hash:/var/lib/alias_sync/auto_aliases");
    assert_eq!(
        result,
        "hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases"
    );
}

#[test]
fn test_add_entry_to_empty() {
    let result = add_entry("", "hash:/var/lib/alias_sync/auto_aliases");
    assert_eq!(result, "hash:/var/lib/alias_sync/auto_aliases");
}

#[test]
fn test_remove_entry() {
    let result = remove_entry(
        "hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases",
        "hash:/var/lib/alias_sync/auto_aliases",
    );
    assert_eq!(result, "hash:/etc/aliases");
}

#[test]
fn test_remove_entry_only_one() {
    let result = remove_entry(
        "hash:/var/lib/alias_sync/auto_aliases",
        "hash:/var/lib/alias_sync/auto_aliases",
    );
    assert_eq!(result, "");
}

// ── remove_marked_block ──────────────────────────────────────────────

#[test]
fn test_remove_marked_block() {
    let contents = format!(
        "# Manual entry\nmanual@example.com    smtp:[relay]\n\
         {BLOCK_START}\nmakeaddress@example.com    alias_handler:\n{BLOCK_END}\n\
         # Another manual entry\nother@example.com    smtp:[relay]\n"
    );

    let result = remove_marked_block(&contents);

    assert!(result.contains("manual@example.com"));
    assert!(result.contains("other@example.com"));
    assert!(!result.contains("makeaddress@example.com"));
    assert!(!result.contains(BLOCK_START));
    assert!(!result.contains(BLOCK_END));
}

#[test]
fn test_remove_marked_block_no_markers() {
    let contents = "# Manual entry\nmanual@example.com    smtp:[relay]\n";
    let result = remove_marked_block(contents);
    assert_eq!(result, contents);
}

#[test]
fn test_remove_marked_block_preserves_surrounding() {
    let contents = format!("before\n{BLOCK_START}\nstuff\n{BLOCK_END}\nafter\n");
    let result = remove_marked_block(&contents);
    assert_eq!(result, "before\nafter\n");
}

// ── PostfixConfigReport::nothing_to_do ───────────────────────────────

#[test]
fn test_nothing_to_do_all_configured() {
    let report = PostfixConfigReport {
        domains: vec!["example.com".to_string()],
        transport_block: String::new(),
        transport_file: std::path::PathBuf::from("/tmp/transport"),
        alias_maps_current: String::new(),
        alias_maps_needs_update: false,
        alias_maps_new: String::new(),
        alias_database_current: String::new(),
        alias_database_needs_update: false,
        alias_database_new: String::new(),
        transport_maps_current: String::new(),
        transport_maps_needs_update: false,
        transport_maps_new: String::new(),
        our_alias_entry: String::new(),
        our_transport_entry: String::new(),
        transport_file_has_block: true,
        makealias_user_conflict: false,
        makealias_alias_conflict: false,
    };
    assert!(report.nothing_to_do());
}

#[test]
fn test_nothing_to_do_false_when_alias_maps_needed() {
    let report = PostfixConfigReport {
        domains: vec!["example.com".to_string()],
        transport_block: String::new(),
        transport_file: std::path::PathBuf::from("/tmp/transport"),
        alias_maps_current: String::new(),
        alias_maps_needs_update: true,
        alias_maps_new: String::new(),
        alias_database_current: String::new(),
        alias_database_needs_update: false,
        alias_database_new: String::new(),
        transport_maps_current: String::new(),
        transport_maps_needs_update: false,
        transport_maps_new: String::new(),
        our_alias_entry: String::new(),
        our_transport_entry: String::new(),
        transport_file_has_block: true,
        makealias_user_conflict: false,
        makealias_alias_conflict: false,
    };
    assert!(!report.nothing_to_do());
}
