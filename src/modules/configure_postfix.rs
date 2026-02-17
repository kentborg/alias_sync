//! Postfix configuration management for alias_sync.
//!
//! Implements the `configure-postfix` subcommand: inspects current Postfix
//! configuration, builds a report of needed changes, and optionally applies
//! them. Also provides `remove_postfix_config` for clean purge.

use std::collections::HashSet;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::constants::{ALIAS_FILE_PATH, MAKEALIAS_ADDRESS, PKG_NAME, TRANSPORT_FILE_PATH};
use super::postfix::{query_postconf, reload_postfix, run_postmap};
use super::runtime_config::resolve_path;

// ── Marker comments for managed block in transport file ──────────────

const BLOCK_START: &str = "# >>> alias_sync managed entries - do not edit <<<";
const BLOCK_END: &str = "# <<< alias_sync managed entries >>>";

// ── Pure functions (no I/O, easy to test) ────────────────────────────

/// Filter `mydestination` domains to those we need transport entries for.
///
/// Splits on commas and whitespace (Postfix accepts both). Excludes:
/// empty, `localhost` and `localhost.*` variants, starts with `$`,
/// bare hostnames (no dot), subdomains (more than one dot), exact
/// match of `myhostname`. Deduplicates.
pub fn filter_domains(mydestination: &str, myhostname: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();

    // Postfix mydestination accepts both comma and whitespace separators.
    // Split on commas first, then split each piece on whitespace.
    for comma_part in mydestination.split(',') {
        for token in comma_part.split_whitespace() {
            let domain = token.to_string();

            if domain.is_empty() {
                continue;
            }
            if domain.eq_ignore_ascii_case("localhost")
                || domain.to_lowercase().starts_with("localhost.")
            {
                continue;
            }
            if domain.starts_with('$') {
                continue;
            }
            if !domain.contains('.') {
                continue;
            }
            // Exclude subdomains (more than one dot) -- these are
            // typically hostnames in mydestination, not mail domains.
            if domain.chars().filter(|&c| c == '.').count() > 1 {
                continue;
            }
            if domain.eq_ignore_ascii_case(myhostname) {
                continue;
            }
            let lower = domain.to_lowercase();
            if seen.insert(lower) {
                result.push(domain);
            }
        }
    }

    result
}

/// Generate the marked transport block for the given domains.
pub fn generate_transport_block(domains: &[String]) -> String {
    let mut block = String::new();
    block.push_str(BLOCK_START);
    block.push('\n');
    for domain in domains {
        block.push_str(&format!("{MAKEALIAS_ADDRESS}@{domain}    alias_handler:\n"));
    }
    block.push_str(BLOCK_END);
    block.push('\n');
    block
}

/// Check whether a comma-separated postconf value already contains our entry.
pub fn needs_entry(current_value: &str, our_entry: &str) -> bool {
    !current_value
        .split(',')
        .any(|part| part.trim() == our_entry)
}

/// Append our entry to a comma-separated postconf value.
pub fn add_entry(current_value: &str, our_entry: &str) -> String {
    let trimmed = current_value.trim();
    if trimmed.is_empty() {
        our_entry.to_string()
    } else {
        format!("{trimmed}, {our_entry}")
    }
}

/// Remove our entry from a comma-separated postconf value.
pub fn remove_entry(current_value: &str, our_entry: &str) -> String {
    let parts: Vec<&str> = current_value
        .split(',')
        .map(|s| s.trim())
        .filter(|s| *s != our_entry)
        .collect();
    parts.join(", ")
}

/// Remove the marked block from file contents, preserving other entries.
pub fn remove_marked_block(file_contents: &str) -> String {
    let mut result = String::new();
    let mut in_block = false;

    for line in file_contents.lines() {
        if line == BLOCK_START {
            in_block = true;
            continue;
        }
        if line == BLOCK_END {
            in_block = false;
            continue;
        }
        if !in_block {
            result.push_str(line);
            result.push('\n');
        }
    }

    result
}

// ── Report struct ────────────────────────────────────────────────────

/// Describes all changes needed to configure Postfix for alias_sync.
pub struct PostfixConfigReport {
    /// Domains extracted from mydestination.
    pub domains: Vec<String>,

    /// The transport file content to write (with markers).
    pub transport_block: String,

    /// Path to the transport file (resolved with base_path).
    pub transport_file: std::path::PathBuf,

    /// Current alias_maps value and whether we need to add our entry.
    pub alias_maps_current: String,
    pub alias_maps_needs_update: bool,
    pub alias_maps_new: String,

    /// Current alias_database value and whether we need to add our entry.
    pub alias_database_current: String,
    pub alias_database_needs_update: bool,
    pub alias_database_new: String,

    /// Current transport_maps value and whether we need to add our entry.
    pub transport_maps_current: String,
    pub transport_maps_needs_update: bool,
    pub transport_maps_new: String,

    /// Our alias file entry (e.g., "hash:/var/lib/alias_sync/auto_aliases").
    pub our_alias_entry: String,

    /// Our transport entry (e.g., "hash:/etc/postfix/transport").
    pub our_transport_entry: String,

    /// Whether the transport file already has our marked block.
    pub transport_file_has_block: bool,

    /// Warning: MAKEALIAS_ADDRESS exists as a Unix user.
    pub makealias_user_conflict: bool,

    /// Warning: MAKEALIAS_ADDRESS found in existing alias files.
    pub makealias_alias_conflict: bool,
}

impl PostfixConfigReport {
    /// Returns true if no changes are needed.
    pub fn nothing_to_do(&self) -> bool {
        !self.alias_maps_needs_update
            && !self.alias_database_needs_update
            && !self.transport_maps_needs_update
            && self.transport_file_has_block
    }
}

// ── Report building (queries postconf, no mutations) ─────────────────

/// Build a report of needed Postfix configuration changes.
pub fn build_report(base_path: &Path) -> Result<PostfixConfigReport> {
    let mydestination = query_postconf("mydestination").context("querying mydestination")?;
    let myhostname = query_postconf("myhostname").context("querying myhostname")?;
    let alias_maps = query_postconf("alias_maps").context("querying alias_maps")?;
    let alias_database = query_postconf("alias_database").context("querying alias_database")?;
    let transport_maps = query_postconf("transport_maps").context("querying transport_maps")?;

    let domains = filter_domains(&mydestination, &myhostname);

    let alias_file = resolve_path(base_path, ALIAS_FILE_PATH);
    let alias_file_str = alias_file.to_string_lossy();
    let our_alias_entry = format!("hash:{alias_file_str}");

    let transport_file = resolve_path(base_path, TRANSPORT_FILE_PATH);
    let transport_file_str = transport_file.to_string_lossy();
    let our_transport_entry = format!("hash:{transport_file_str}");

    let transport_block = generate_transport_block(&domains);

    // Check if transport file already has our block.
    let transport_file_has_block = transport_file
        .exists()
        .then(|| fs::read_to_string(&transport_file).ok())
        .flatten()
        .map(|contents| contents.contains(BLOCK_START))
        .unwrap_or(false);

    let alias_maps_needs_update = needs_entry(&alias_maps, &our_alias_entry);
    let alias_maps_new = if alias_maps_needs_update {
        add_entry(&alias_maps, &our_alias_entry)
    } else {
        alias_maps.clone()
    };

    let alias_database_needs_update = needs_entry(&alias_database, &our_alias_entry);
    let alias_database_new = if alias_database_needs_update {
        add_entry(&alias_database, &our_alias_entry)
    } else {
        alias_database.clone()
    };

    let transport_maps_needs_update = needs_entry(&transport_maps, &our_transport_entry);
    let transport_maps_new = if transport_maps_needs_update {
        add_entry(&transport_maps, &our_transport_entry)
    } else {
        transport_maps.clone()
    };

    // Check for MAKEALIAS_ADDRESS conflicts.
    let makealias_user_conflict = check_makealias_user_exists();
    let makealias_alias_conflict = check_makealias_in_alias_files(&alias_maps, base_path);

    Ok(PostfixConfigReport {
        domains,
        transport_block,
        transport_file,
        alias_maps_current: alias_maps,
        alias_maps_needs_update,
        alias_maps_new,
        alias_database_current: alias_database,
        alias_database_needs_update,
        alias_database_new,
        transport_maps_current: transport_maps,
        transport_maps_needs_update,
        transport_maps_new,
        our_alias_entry,
        our_transport_entry,
        transport_file_has_block,
        makealias_user_conflict,
        makealias_alias_conflict,
    })
}

/// Check if MAKEALIAS_ADDRESS exists as a Unix user.
fn check_makealias_user_exists() -> bool {
    std::process::Command::new("getent")
        .args(["passwd", MAKEALIAS_ADDRESS])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Check if MAKEALIAS_ADDRESS appears in any existing alias file.
fn check_makealias_in_alias_files(alias_maps: &str, base_path: &Path) -> bool {
    let needle = format!("{MAKEALIAS_ADDRESS}:");

    for entry in alias_maps.split(',') {
        let entry = entry.trim();
        let path_str = entry
            .strip_prefix("hash:")
            .or_else(|| entry.strip_prefix("lmdb:"))
            .or_else(|| entry.strip_prefix("texthash:"))
            .unwrap_or(entry);

        let resolved = resolve_path(base_path, path_str);
        if let Ok(contents) = fs::read_to_string(&resolved) {
            for line in contents.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with(&needle) {
                    return true;
                }
            }
        }
    }

    false
}

/// Print the report to stderr.
pub fn print_report(report: &PostfixConfigReport) {
    eprintln!("=== {PKG_NAME}: Postfix configuration report ===");
    eprintln!();

    if report.domains.is_empty() {
        eprintln!("WARNING: No domains found in mydestination.");
        eprintln!("  The transport file will have no entries.");
        eprintln!();
    } else {
        eprintln!("Domains (from mydestination):");
        for domain in &report.domains {
            eprintln!("  {domain}");
        }
        eprintln!();
    }

    // Warnings.
    if report.makealias_user_conflict {
        eprintln!(
            "WARNING: '{MAKEALIAS_ADDRESS}' exists as a Unix user. \
             This may conflict with alias delivery."
        );
        eprintln!();
    }
    if report.makealias_alias_conflict {
        eprintln!(
            "WARNING: '{MAKEALIAS_ADDRESS}' already appears in an existing alias file. \
             This may conflict."
        );
        eprintln!();
    }

    // Transport file.
    if report.transport_file_has_block {
        eprintln!(
            "1. Transport file ({}) -- already has managed block, will update",
            report.transport_file.display()
        );
    } else {
        eprintln!(
            "1. Transport file ({}) -- will write managed block",
            report.transport_file.display()
        );
    }
    eprintln!();

    // alias_maps.
    if report.alias_maps_needs_update {
        eprintln!("2. alias_maps -- will add {}", report.our_alias_entry);
        eprintln!("   Current:  {}", report.alias_maps_current);
        eprintln!("   New:      {}", report.alias_maps_new);
    } else {
        eprintln!("2. alias_maps -- already configured");
    }
    eprintln!();

    // alias_database.
    if report.alias_database_needs_update {
        eprintln!("3. alias_database -- will add {}", report.our_alias_entry);
        eprintln!("   Current:  {}", report.alias_database_current);
        eprintln!("   New:      {}", report.alias_database_new);
    } else {
        eprintln!("3. alias_database -- already configured");
    }
    eprintln!();

    // transport_maps.
    if report.transport_maps_needs_update {
        eprintln!(
            "4. transport_maps -- will add {}",
            report.our_transport_entry
        );
        eprintln!("   Current:  {}", report.transport_maps_current);
        eprintln!("   New:      {}", report.transport_maps_new);
    } else {
        eprintln!("4. transport_maps -- already configured");
    }
    eprintln!();

    // master.cf reminder (always shown, we can't modify it programmatically).
    eprintln!("5. Ensure /etc/postfix/master.cf contains:");
    eprintln!();
    eprintln!("   alias_handler  unix  -  n  n  -  -  pipe");
    eprintln!("       flags=F user={PKG_NAME}");
    eprintln!("       argv=/usr/sbin/{PKG_NAME} pipe");
    eprintln!("       --sasl-user ${{sasl_username}}");
    eprintln!("       --sender ${{sender}}");
    eprintln!("       --recipient ${{recipient}}");
    eprintln!();

    if report.nothing_to_do() {
        eprintln!("Nothing to do -- Postfix is already configured.");
    }
}

// ── Apply (mutations, strict error handling) ─────────────────────────

/// Apply all Postfix configuration changes described in the report.
///
/// Writes the transport file, runs postmap, sets postconf values,
/// and reloads Postfix. Bails on any failure -- never reloads if
/// something went wrong.
pub fn apply_postfix_config(report: &PostfixConfigReport, base_path: &Path) -> Result<()> {
    // 1. Write transport file (replace managed block, preserve other entries).
    let transport_file = &report.transport_file;
    let existing = if transport_file.exists() {
        fs::read_to_string(transport_file)
            .with_context(|| format!("reading {}", transport_file.display()))?
    } else {
        String::new()
    };

    let cleaned = remove_marked_block(&existing);
    let mut new_contents = cleaned;
    new_contents.push_str(&report.transport_block);

    // Ensure parent directory exists.
    if let Some(parent) = transport_file.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }

    fs::write(transport_file, &new_contents)
        .with_context(|| format!("writing {}", transport_file.display()))?;
    eprintln!("  Wrote {}", transport_file.display());

    // 2. Run postmap -- bail on failure.
    run_postmap(transport_file)
        .with_context(|| format!("running postmap on {}", transport_file.display()))?;
    eprintln!("  Ran postmap {}", transport_file.display());

    // 3. Verify .db exists.
    let db_path = transport_file.with_extension("db");
    // Some systems use transport.db, others use the cdb extension.
    // Check the common .db extension.
    if !db_path.exists() {
        bail!("postmap succeeded but {} does not exist", db_path.display());
    }

    // 4. Set postconf values.
    if report.alias_maps_needs_update {
        set_postconf("alias_maps", &report.alias_maps_new)?;
        eprintln!("  Set alias_maps = {}", report.alias_maps_new);
    }

    if report.alias_database_needs_update {
        set_postconf("alias_database", &report.alias_database_new)?;
        eprintln!("  Set alias_database = {}", report.alias_database_new);
    }

    if report.transport_maps_needs_update {
        set_postconf("transport_maps", &report.transport_maps_new)?;
        eprintln!("  Set transport_maps = {}", report.transport_maps_new);
    }

    // 5. Reload Postfix.
    reload_postfix().context("reloading Postfix")?;
    eprintln!("  Reloaded Postfix");

    // Also run postalias on the alias file to ensure .db is up to date.
    let alias_file = resolve_path(base_path, ALIAS_FILE_PATH);
    if alias_file.exists() {
        super::postfix::run_postalias(&alias_file)
            .with_context(|| format!("running postalias on {}", alias_file.display()))?;
    }

    Ok(())
}

/// Set a Postfix configuration parameter via `postconf param=value`.
fn set_postconf(param: &str, value: &str) -> Result<()> {
    let arg = format!("{param} = {value}");
    let status = std::process::Command::new("postconf")
        .arg(&arg)
        .status()
        .with_context(|| format!("running postconf \"{arg}\""))?;

    if !status.success() {
        bail!(
            "postconf \"{arg}\" failed with exit code {:?}",
            status.code()
        );
    }

    Ok(())
}

// ── Purge ────────────────────────────────────────────────────────────

/// Remove our Postfix configuration. Best-effort: logs errors, doesn't fail.
pub fn remove_postfix_config(base_path: &Path) -> Result<()> {
    let transport_file = resolve_path(base_path, TRANSPORT_FILE_PATH);
    let alias_file = resolve_path(base_path, ALIAS_FILE_PATH);
    let alias_file_str = alias_file.to_string_lossy();
    let our_alias_entry = format!("hash:{alias_file_str}");
    let transport_file_str = transport_file.to_string_lossy();
    let our_transport_entry = format!("hash:{transport_file_str}");

    // 1. Remove our block from transport file.
    if transport_file.exists() {
        match fs::read_to_string(&transport_file) {
            Ok(contents) => {
                if contents.contains(BLOCK_START) {
                    let cleaned = remove_marked_block(&contents);
                    if let Err(e) = fs::write(&transport_file, &cleaned) {
                        log::error!("failed to update {}: {e}", transport_file.display());
                    } else {
                        eprintln!("  Removed managed block from {}", transport_file.display());
                        // Re-run postmap on the cleaned file.
                        if let Err(e) = run_postmap(&transport_file) {
                            log::error!("postmap failed: {e}");
                        }
                    }
                }
            }
            Err(e) => {
                log::error!("failed to read {}: {e}", transport_file.display());
            }
        }
    }

    // 2. Clean postconf values.
    if let Ok(val) = query_postconf("alias_maps")
        && !needs_entry(&val, &our_alias_entry)
    {
        let cleaned = remove_entry(&val, &our_alias_entry);
        if let Err(e) = set_postconf("alias_maps", &cleaned) {
            log::error!("failed to clean alias_maps: {e}");
        } else {
            eprintln!("  Cleaned alias_maps");
        }
    }

    if let Ok(val) = query_postconf("alias_database")
        && !needs_entry(&val, &our_alias_entry)
    {
        let cleaned = remove_entry(&val, &our_alias_entry);
        if let Err(e) = set_postconf("alias_database", &cleaned) {
            log::error!("failed to clean alias_database: {e}");
        } else {
            eprintln!("  Cleaned alias_database");
        }
    }

    if let Ok(val) = query_postconf("transport_maps")
        && !needs_entry(&val, &our_transport_entry)
    {
        let cleaned = remove_entry(&val, &our_transport_entry);
        if let Err(e) = set_postconf("transport_maps", &cleaned) {
            log::error!("failed to clean transport_maps: {e}");
        } else {
            eprintln!("  Cleaned transport_maps");
        }
    }

    // 3. Reload Postfix (best-effort).
    if let Err(e) = reload_postfix() {
        log::error!("failed to reload Postfix: {e}");
    } else {
        eprintln!("  Reloaded Postfix");
    }

    Ok(())
}

// ── Entry point ──────────────────────────────────────────────────────

/// Run the `configure-postfix` subcommand.
pub fn run_configure_postfix(base_path: &Path) -> Result<()> {
    let report = build_report(base_path)?;
    print_report(&report);

    if report.nothing_to_do() {
        return Ok(());
    }

    if std::io::stdin().is_terminal() {
        eprint!("Apply? [y/N] ");
        io::stderr().flush()?;

        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let input = input.trim();

        if !input.eq_ignore_ascii_case("y") && !input.eq_ignore_ascii_case("yes") {
            eprintln!("Aborted.");
            return Ok(());
        }

        apply_postfix_config(&report, base_path)?;
        eprintln!();
        eprintln!("Postfix configuration applied successfully.");
    } else {
        eprintln!("Non-interactive mode: showing report only.");
        eprintln!("Run interactively to apply, or use the functions programmatically.");
    }

    Ok(())
}

#[cfg(test)]
#[path = "configure_postfix_tests.rs"]
mod tests;
