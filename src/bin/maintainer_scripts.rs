//! Multi-call binary implementing dpkg maintainer scripts (postinst,
//! prerm, postrm) as compiled Rust. Dispatches on argv\[0\].
//!
//! dpkg stores these independently in /var/lib/dpkg/info/, so even
//! the postrm survives package removal.
//!
//! Uses eprintln! for output (not syslog) because this runs during
//! dpkg operations, not as a daemon.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use alias_sync::modules::constants::{BASE_PATH_ENV, PKG_NAME};
use alias_sync::modules::installation;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{PKG_NAME}: maintainer script error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| String::from("maintainer_scripts"));

    let name = PathBuf::from(&argv0);
    let name = name
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("maintainer_scripts");
    // dpkg stores scripts as "{package}.{script}" (e.g. "alias-sync.postinst")
    // in /var/lib/dpkg/info/. The deb package name uses hyphens while
    // CARGO_PKG_NAME uses underscores. Strip everything up to and including
    // the last '.' to handle both conventions and any package name.
    let name = match name.rsplit_once('.') {
        Some((_, suffix)) => suffix,
        None => name,
    };

    // Derive base_path from DPKG_ROOT (default: /).
    let dpkg_root = std::env::var("DPKG_ROOT").unwrap_or_default();
    let base_path = if dpkg_root.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(&dpkg_root)
    };

    // When DPKG_ROOT is set, prepend mock paths and export BASE_PATH_ENV
    // so that alias_sync and mock commands inherit the correct root.
    if !dpkg_root.is_empty() {
        setup_alternate_root(&base_path);
    }

    // Prepend {base_path}/usr/sbin and {base_path}/usr/bin to PATH
    // so external commands resolve correctly in both modes.
    installation::prepend_base_path_to_path(&base_path);

    let args: Vec<String> = std::env::args().skip(1).collect();

    match name {
        "postinst" => handle_postinst(&base_path, &args),
        "prerm" => handle_prerm(&base_path, &args),
        "postrm" => handle_postrm(&base_path, &args),
        "maintainer_scripts" => {
            eprintln!(
                "maintainer_scripts: invoke as postinst, prerm, or postrm \
                 (via symlink or dpkg-installed copy)"
            );
            eprintln!("This binary is not meant to be run directly.");
            Ok(())
        }
        _ => {
            eprintln!(
                "maintainer_scripts: unknown script '{name}'. \
                 Expected postinst, prerm, or postrm."
            );
            std::process::exit(1);
        }
    }
}

/// Set up PATH and environment for alternate-root installs.
fn setup_alternate_root(base_path: &Path) {
    // Export BASE_PATH_ENV so alias_sync setup and mock commands
    // resolve paths under the alternate root.
    let base_str = base_path.to_string_lossy();
    // SAFETY: Called early in main() before spawning threads.
    unsafe { std::env::set_var(BASE_PATH_ENV, &*base_str) };
}

/// Handle postinst: configure [old-version]
fn handle_postinst(base_path: &Path, args: &[String]) -> anyhow::Result<()> {
    let action = args.first().map(|s| s.as_str()).unwrap_or("");

    match action {
        "configure" => {
            // dpkg passes an empty string (not absent arg) for first install.
            let old_version = args.get(1).map(|s| s.as_str()).filter(|s| !s.is_empty());
            if old_version.is_some() {
                // Upgrade.
                installation::postinst_configure_upgrade(base_path)
            } else {
                // First install.
                installation::postinst_configure_first_install(base_path)
            }
        }
        "abort-upgrade" | "abort-remove" | "abort-deconfigure" => {
            // Recovery actions — no special handling needed.
            Ok(())
        }
        _ => {
            eprintln!("postinst: unknown action '{action}'");
            Ok(())
        }
    }
}

/// Handle prerm: remove, upgrade, deconfigure, failed-upgrade.
fn handle_prerm(base_path: &Path, _args: &[String]) -> anyhow::Result<()> {
    installation::prerm(base_path)
}

/// Handle postrm: purge, remove, upgrade, etc.
fn handle_postrm(base_path: &Path, args: &[String]) -> anyhow::Result<()> {
    let action = args.first().map(|s| s.as_str()).unwrap_or("");

    match action {
        "purge" => installation::postrm_purge(base_path),
        // remove, upgrade, failed-upgrade, abort-install, abort-upgrade, disappear
        _ => Ok(()),
    }
}
