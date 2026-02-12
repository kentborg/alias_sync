//! Installation logic for setup, maintainer scripts, and packaging.
//!
//! Contains the setup subcommand implementation (directory creation,
//! certificate generation, config writing), postinst/prerm/postrm
//! logic, and command execution helpers.

use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::constants::{
    ALIAS_FILE_PATH, CONFIG_DIR, MAKEALIAS_ADDRESS, PEER_CERT, PKG_NAME, SERVER_CERT, SERVER_KEY,
    VAR_LIB_DIR,
};
use super::runtime_config::resolve_path;

// ── Command execution helpers ────────────────────────────────────────

/// Run a command, log it, and check for success.
pub fn run_cmd(program: &str, args: &[&str]) -> Result<()> {
    eprintln!("  Running: {} {}", program, args.join(" "));
    let status = Command::new(program)
        .args(args)
        .status()
        .with_context(|| format!("failed to execute {program}"))?;

    if !status.success() {
        bail!(
            "{} {} failed with exit code {:?}",
            program,
            args.join(" "),
            status.code()
        );
    }
    Ok(())
}

/// Run a command, return whether it succeeded. Does not fail on non-zero exit.
pub fn run_cmd_allow_failure(program: &str, args: &[&str]) -> bool {
    eprintln!("  Running: {} {}", program, args.join(" "));
    match Command::new(program).args(args).status() {
        Ok(status) => status.success(),
        Err(e) => {
            eprintln!("  Warning: failed to execute {program}: {e}");
            false
        }
    }
}

/// Run a command and capture its stdout as a string.
pub fn run_cmd_stdout(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("failed to execute {program}"))?;

    if !output.status.success() {
        bail!(
            "{} {} failed with exit code {:?}",
            program,
            args.join(" "),
            output.status.code()
        );
    }

    String::from_utf8(output.stdout).context("command output is not valid UTF-8")
}

/// Check whether a command exists on PATH.
fn command_exists(program: &str) -> bool {
    Command::new("which")
        .arg(program)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

// ── Certificate generation ───────────────────────────────────────────

/// Generate a self-signed EC P-256 certificate with the given CN.
///
/// Returns `(key_pem, cert_pem)`.
fn generate_self_signed_cert(cn: &str) -> Result<(String, String)> {
    use rcgen::{CertificateParams, DistinguishedName, KeyPair};
    use time::OffsetDateTime;

    let key_pair = KeyPair::generate().context("generating EC key pair")?;

    let mut dn = DistinguishedName::new();
    dn.push(rcgen::DnType::CommonName, cn);

    let mut params = CertificateParams::default();
    params.distinguished_name = dn;

    // 10-year validity.
    let now = OffsetDateTime::now_utc();
    params.not_before = now;
    params.not_after = now
        .checked_add(time::Duration::days(3650))
        .context("computing certificate expiry")?;

    let cert = params
        .self_signed(&key_pair)
        .context("generating self-signed certificate")?;

    Ok((key_pair.serialize_pem(), cert.pem()))
}

/// Get the system hostname for certificate CN.
fn get_hostname() -> String {
    // Try reading /etc/hostname first (works in containers too).
    if let Ok(name) = fs::read_to_string("/etc/hostname") {
        let trimmed = name.trim().to_string();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    "localhost".to_string()
}

// ── Setup subcommand ─────────────────────────────────────────────────

/// Run the `setup` subcommand: create directories, config, certs, alias file.
pub fn run_setup(
    base_path: &Path,
    listen_port: Option<u16>,
    peer_address: Option<String>,
) -> Result<()> {
    let config_dir = resolve_path(base_path, CONFIG_DIR);
    let var_lib_dir = resolve_path(base_path, VAR_LIB_DIR);
    let alias_file = resolve_path(base_path, ALIAS_FILE_PATH);

    // 1. Create directories (idempotent).
    if !config_dir.exists() {
        eprintln!("Creating {}", config_dir.display());
        fs::create_dir_all(&config_dir)
            .with_context(|| format!("creating {}", config_dir.display()))?;
    }

    if !var_lib_dir.exists() {
        eprintln!("Creating {}", var_lib_dir.display());
        fs::create_dir_all(&var_lib_dir)
            .with_context(|| format!("creating {}", var_lib_dir.display()))?;
    }

    // 2. Write config.toml if it doesn't exist.
    let config_file = config_dir.join("config.toml");
    if !config_file.exists() {
        let (port, addr) = get_setup_config_values(listen_port, peer_address)?;

        eprintln!("Writing {}", config_file.display());
        let config_contents = format!("listen_port = {port}\npeer_address = \"{addr}\"\n");
        fs::write(&config_file, config_contents)
            .with_context(|| format!("writing {}", config_file.display()))?;
    } else {
        eprintln!("Config file already exists: {}", config_file.display());
    }

    // 3. Generate server.key and server.crt if they don't exist.
    let key_file = config_dir.join(SERVER_KEY);
    let cert_file = config_dir.join(SERVER_CERT);
    if !key_file.exists() {
        let hostname = get_hostname();
        let cn = format!("alias-sync-{hostname}");
        eprintln!("Generating certificates (CN={cn})");

        let (key_pem, cert_pem) = generate_self_signed_cert(&cn)?;

        fs::write(&key_file, key_pem).with_context(|| format!("writing {}", key_file.display()))?;
        fs::write(&cert_file, cert_pem)
            .with_context(|| format!("writing {}", cert_file.display()))?;
    } else {
        eprintln!("Certificates already exist: {}", key_file.display());
    }

    // 4. Create empty alias file if it doesn't exist.
    if !alias_file.exists() {
        eprintln!("Creating {}", alias_file.display());
        fs::write(&alias_file, "").with_context(|| format!("creating {}", alias_file.display()))?;
    }

    // 5. Run postalias on the alias file.
    let alias_file_str = alias_file
        .to_str()
        .context("alias file path is not valid UTF-8")?;
    run_cmd("postalias", &[alias_file_str])?;

    Ok(())
}

/// Get listen_port and peer_address from args, prompting interactively if needed.
fn get_setup_config_values(
    listen_port: Option<u16>,
    peer_address: Option<String>,
) -> Result<(u16, String)> {
    let is_interactive = std::io::stdin().is_terminal();

    let port = match listen_port {
        Some(p) => p,
        None if is_interactive => prompt_value("Listen port", "8001")?,
        None => bail!("--listen-port is required in non-interactive mode"),
    };

    let addr = match peer_address {
        Some(a) => a,
        None if is_interactive => prompt_string("Peer address (host:port)", "localhost:8001")?,
        None => bail!("--peer-address is required in non-interactive mode"),
    };

    Ok((port, addr))
}

/// Prompt for a u16 value with a default.
fn prompt_value(label: &str, default: &str) -> Result<u16> {
    eprint!("{label} [{default}]: ");
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim();
    if input.is_empty() {
        default.parse().context("parsing default value")
    } else {
        input
            .parse()
            .with_context(|| format!("invalid {label}: {input}"))
    }
}

/// Prompt for a string value with a default.
fn prompt_string(label: &str, default: &str) -> Result<String> {
    eprint!("{label} [{default}]: ");
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim();
    if input.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(input.to_string())
    }
}

// ── Postinst ─────────────────────────────────────────────────────────

/// First install: create user, run setup, fix ownership, configure Postfix, start service.
pub fn postinst_configure_first_install(base_path: &Path) -> Result<()> {
    // 1. Create service user if it doesn't exist.
    let getent_status = Command::new("getent")
        .args(["passwd", PKG_NAME])
        .stdout(std::process::Stdio::null())
        .status()
        .context("running getent")?;

    if !getent_status.success() {
        run_cmd(
            "adduser",
            &[
                "--system",
                "--group",
                "--no-create-home",
                "--home",
                "/nonexistent",
                PKG_NAME,
            ],
        )?;
    }

    // 2. Run setup subcommand.
    let base_path_str = base_path.to_str().context("base_path is not valid UTF-8")?;

    let alias_sync_bin = resolve_path(base_path, "/usr/sbin/alias_sync");
    let alias_sync_bin_str = alias_sync_bin
        .to_str()
        .context("binary path is not valid UTF-8")?;

    let listen_port_env = std::env::var("LISTEN_PORT").unwrap_or_else(|_| "8001".to_string());
    let peer_address_env =
        std::env::var("PEER_ADDRESS").unwrap_or_else(|_| "localhost:8001".to_string());

    run_cmd(
        alias_sync_bin_str,
        &[
            "--base-path",
            base_path_str,
            "setup",
            "--listen-port",
            &listen_port_env,
            "--peer-address",
            &peer_address_env,
        ],
    )?;

    // 3. Fix ownership.
    let config_dir = resolve_path(base_path, CONFIG_DIR);
    let var_lib_dir = resolve_path(base_path, VAR_LIB_DIR);
    let config_dir_str = config_dir.to_string_lossy();
    let var_lib_dir_str = var_lib_dir.to_string_lossy();

    let owner_root_pkg = format!("root:{PKG_NAME}");
    let owner_pkg_pkg = format!("{PKG_NAME}:{PKG_NAME}");

    // CONFIG_DIR: root:alias_sync 750
    run_cmd("chown", &[&owner_root_pkg, &config_dir_str])?;
    run_cmd("chmod", &["750", &config_dir_str])?;

    // config.toml: root:alias_sync 640
    let config_toml = config_dir.join("config.toml");
    let config_toml_str = config_toml.to_string_lossy();
    run_cmd("chown", &[&owner_root_pkg, &config_toml_str])?;
    run_cmd("chmod", &["640", &config_toml_str])?;

    // server.key: alias_sync:alias_sync 600
    let key_file = config_dir.join(SERVER_KEY);
    let key_file_str = key_file.to_string_lossy();
    run_cmd("chown", &[&owner_pkg_pkg, &key_file_str])?;
    run_cmd("chmod", &["600", &key_file_str])?;

    // server.crt: alias_sync:alias_sync 644
    let cert_file = config_dir.join(SERVER_CERT);
    let cert_file_str = cert_file.to_string_lossy();
    run_cmd("chown", &[&owner_pkg_pkg, &cert_file_str])?;
    run_cmd("chmod", &["644", &cert_file_str])?;

    // VAR_LIB_DIR + contents: alias_sync:alias_sync
    run_cmd("chown", &["-R", &owner_pkg_pkg, &var_lib_dir_str])?;

    // 4. Postfix configuration guidance.
    postfix_install_guidance(base_path)?;

    // 5. Enable and start service.
    let service_name = format!("{PKG_NAME}.service");
    run_cmd("systemctl", &["daemon-reload"])?;
    run_cmd("systemctl", &["enable", &service_name])?;
    run_cmd("systemctl", &["start", &service_name])?;

    // 6. Print remaining steps.
    eprintln!();
    eprintln!("=== alias-sync: remaining setup ===");
    eprintln!();
    eprintln!("1. Exchange certificates with peer server");
    eprintln!("   Copy this server's {CONFIG_DIR}/server.crt");
    eprintln!("   to the peer server as {CONFIG_DIR}/peer.crt,");
    eprintln!("   and vice versa.");
    eprintln!();
    eprintln!("   The daemon is running and will detect peer.crt");
    eprintln!("   automatically. No restart needed.");
    eprintln!();
    eprintln!("2. Add users to the {PKG_NAME} group for CLI access:");
    eprintln!("   sudo adduser USERNAME {PKG_NAME}");

    Ok(())
}

/// Upgrade: daemon-reload + restart.
pub fn postinst_configure_upgrade(base_path: &Path) -> Result<()> {
    let _ = base_path; // base_path available for future use
    let service_name = format!("{PKG_NAME}.service");
    run_cmd("systemctl", &["daemon-reload"])?;
    run_cmd("systemctl", &["restart", &service_name])?;
    Ok(())
}

/// Print Postfix configuration guidance during first install.
fn postfix_install_guidance(base_path: &Path) -> Result<()> {
    let alias_file_path = resolve_path(base_path, ALIAS_FILE_PATH);
    let alias_file_str = alias_file_path.to_string_lossy();

    eprintln!();
    eprintln!("=== Postfix configuration required ===");
    eprintln!();

    // Query current values.
    let alias_maps = run_cmd_stdout("postconf", &["-h", "alias_maps"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let alias_database = run_cmd_stdout("postconf", &["-h", "alias_database"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let transport_maps = run_cmd_stdout("postconf", &["-h", "transport_maps"])
        .unwrap_or_default()
        .trim()
        .to_string();

    let our_alias_entry = format!("hash:{alias_file_str}");

    // 1. alias_maps
    if alias_maps.contains("auto_aliases") {
        eprintln!("1. alias_maps -- already configured, skipping");
    } else {
        let suggested = if alias_maps.is_empty() {
            our_alias_entry.clone()
        } else {
            format!("{alias_maps}, {our_alias_entry}")
        };
        eprintln!("1. alias_maps -- add our alias file");
        eprintln!();
        eprintln!("   Current:   {alias_maps}");
        eprintln!("   Suggested: {suggested}");
        eprintln!("   Run: sudo postconf \"alias_maps = {suggested}\"");
    }
    eprintln!();

    // 2. alias_database
    if alias_database.contains("auto_aliases") {
        eprintln!("2. alias_database -- already configured, skipping");
    } else {
        let suggested = if alias_database.is_empty() {
            our_alias_entry.clone()
        } else {
            format!("{alias_database}, {our_alias_entry}")
        };
        eprintln!("2. alias_database -- same change");
        eprintln!();
        eprintln!("   Current:   {alias_database}");
        eprintln!("   Suggested: {suggested}");
        eprintln!("   Run: sudo postconf \"alias_database = {suggested}\"");
    }
    eprintln!();

    // 3. transport_maps
    if transport_maps.contains("transport") {
        eprintln!("3. transport_maps -- already configured, skipping");
    } else {
        let suggested = if transport_maps.is_empty() {
            "hash:/etc/postfix/transport".to_string()
        } else {
            format!("{transport_maps}, hash:/etc/postfix/transport")
        };
        eprintln!("3. transport_maps -- add our transport file");
        eprintln!();
        eprintln!("   Current:   {transport_maps}");
        eprintln!("   Suggested: {suggested}");
        eprintln!("   Run: sudo postconf \"transport_maps = {suggested}\"");
    }
    eprintln!();

    // 4. master.cf entry
    eprintln!("4. Add to /etc/postfix/master.cf:");
    eprintln!();
    eprintln!("   alias_handler  unix  -  n  n  -  -  pipe");
    eprintln!("       flags=F user={PKG_NAME}");
    eprintln!("       argv=/usr/sbin/{PKG_NAME} pipe");
    eprintln!("       --sasl-user ${{sasl_username}}");
    eprintln!("       --sender ${{sender}}");
    eprintln!("       --recipient ${{recipient}}");
    eprintln!();

    // 5. Check for MAKEALIAS_ADDRESS conflict before transport entry.
    check_makealias_conflict(base_path, &alias_maps);

    eprintln!("5. Add to /etc/postfix/transport (one line per domain):");
    eprintln!();
    eprintln!("   {MAKEALIAS_ADDRESS}@your-domain.com    alias_handler:");
    eprintln!();

    // Prompt for action.
    eprintln!("Please make these changes now, in another terminal.");
    eprint!("Press Enter when done (or 's' to skip): ");
    io::stderr().flush()?;

    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim();

    if input.eq_ignore_ascii_case("s") {
        eprintln!("Skipped Postfix configuration. Remember to do it manually.");
    } else {
        // Run postmap and postfix reload.
        run_cmd_allow_failure("postmap", &["/etc/postfix/transport"]);
        run_cmd_allow_failure("postfix", &["reload"]);
    }

    Ok(())
}

/// Check whether MAKEALIAS_ADDRESS conflicts with existing users or aliases.
fn check_makealias_conflict(base_path: &Path, alias_maps: &str) {
    let _ = base_path; // available for future use

    // Check Unix user.
    let getent_status = Command::new("getent")
        .args(["passwd", MAKEALIAS_ADDRESS])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();

    if let Ok(status) = getent_status
        && status.success()
    {
        eprintln!(
            "   WARNING: '{MAKEALIAS_ADDRESS}' exists as a Unix user. \
             This may conflict with alias delivery."
        );
        eprintln!();
    }

    // Check existing alias files for the address.
    for entry in alias_maps.split(',') {
        let entry = entry.trim();
        if let Some(path) = entry.strip_prefix("hash:")
            && let Ok(contents) = fs::read_to_string(path)
        {
            for line in contents.lines() {
                let trimmed = line.trim();
                if trimmed.starts_with(MAKEALIAS_ADDRESS)
                    && trimmed
                        .get(MAKEALIAS_ADDRESS.len()..)
                        .map(|rest| rest.starts_with(':') || rest.starts_with(' '))
                        .unwrap_or(false)
                {
                    eprintln!(
                        "   WARNING: '{MAKEALIAS_ADDRESS}' already appears in {path}. \
                         This may conflict."
                    );
                    eprintln!();
                    break;
                }
            }
        }
    }
}

// ── Prerm ────────────────────────────────────────────────────────────

/// Stop and disable the service. Called for all prerm actions.
pub fn prerm(base_path: &Path) -> Result<()> {
    let _ = base_path; // available for future use
    let service_name = format!("{PKG_NAME}.service");
    run_cmd_allow_failure("systemctl", &["stop", &service_name]);
    run_cmd_allow_failure("systemctl", &["disable", &service_name]);
    Ok(())
}

// ── Postrm purge ─────────────────────────────────────────────────────

/// Remove config files, data files, service user, and print Postfix guidance.
pub fn postrm_purge(base_path: &Path) -> Result<()> {
    let config_dir = resolve_path(base_path, CONFIG_DIR);
    let var_lib_dir = resolve_path(base_path, VAR_LIB_DIR);

    // 1. Remove config files.
    let config_files = ["config.toml", SERVER_KEY, SERVER_CERT, PEER_CERT];
    for name in &config_files {
        let path = config_dir.join(name);
        if path.exists() {
            eprintln!("  Removing {}", path.display());
            let _ = fs::remove_file(&path);
        }
    }
    // Remove config dir if empty.
    if config_dir.exists() {
        let _ = fs::remove_dir(&config_dir);
    }

    // 2. Remove data files.
    let data_files = ["auto_aliases", "auto_aliases.db"];
    for name in &data_files {
        let path = var_lib_dir.join(name);
        if path.exists() {
            eprintln!("  Removing {}", path.display());
            let _ = fs::remove_file(&path);
        }
    }
    // Remove transaction files (staged.* and sent.*).
    if var_lib_dir.exists()
        && let Ok(entries) = fs::read_dir(&var_lib_dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.starts_with("staged.") || name_str.starts_with("sent.") {
                eprintln!("  Removing {}", entry.path().display());
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    // Remove var_lib dir if empty.
    if var_lib_dir.exists() {
        let _ = fs::remove_dir(&var_lib_dir);
    }

    // 3. Remove service user and group.
    run_cmd_allow_failure("deluser", &["--quiet", "--system", PKG_NAME]);
    run_cmd_allow_failure("delgroup", &["--quiet", "--system", PKG_NAME]);

    // 4. Postfix cleanup guidance.
    postfix_purge_guidance(base_path);

    Ok(())
}

/// Print Postfix cleanup guidance on purge.
fn postfix_purge_guidance(base_path: &Path) {
    let _ = base_path; // available for future use

    if !command_exists("postconf") {
        return;
    }

    eprintln!();
    eprintln!("=== Postfix cleanup suggested ===");
    eprintln!();

    // Check alias_maps.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "alias_maps"]) {
        let val = val.trim();
        if val.contains("auto_aliases") {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains("auto_aliases"))
                .collect();
            eprintln!("  alias_maps currently: {val}");
            eprintln!("  Suggested:            {}", cleaned.join(", "));
            eprintln!();
        }
    }

    // Check alias_database.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "alias_database"]) {
        let val = val.trim();
        if val.contains("auto_aliases") {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains("auto_aliases"))
                .collect();
            eprintln!("  alias_database currently: {val}");
            eprintln!("  Suggested:                {}", cleaned.join(", "));
            eprintln!();
        }
    }

    // Check transport_maps.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "transport_maps"]) {
        let val = val.trim();
        if val.contains("transport") {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains("transport"))
                .collect();
            eprintln!("  transport_maps currently: {val}");
            eprintln!("  Suggested:                {}", cleaned.join(", "));
            eprintln!();
        }
    }

    eprintln!("  Remove from /etc/postfix/master.cf:");
    eprintln!("    The alias_handler transport block");
    eprintln!();
    eprintln!("  Remove from /etc/postfix/transport:");
    eprintln!("    Any {MAKEALIAS_ADDRESS}@ entries");
    eprintln!();
    eprintln!("  Then: sudo postmap /etc/postfix/transport && sudo postfix reload");
}

// ── Prepend debug paths to PATH ──────────────────────────────────────

/// Prepend `{base_path}/usr/sbin` and `{base_path}/usr/bin` to PATH.
///
/// This ensures mock commands (in debug) or real commands (in production,
/// where base_path is `/`) are found first.
pub fn prepend_base_path_to_path(base_path: &Path) {
    let sbin = base_path.join("usr/sbin");
    let bin = base_path.join("usr/bin");
    let current_path = std::env::var("PATH").unwrap_or_default();
    let new_path = format!("{}:{}:{}", sbin.display(), bin.display(), current_path);
    // SAFETY: Called early in main() before spawning threads.
    unsafe { std::env::set_var("PATH", &new_path) };
}

// ── Tests ────────────────────────────────────────────────────────────

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    // SAFETY: Tests run single-threaded per process (cargo test default).
    // PATH manipulation is safe in this context.

    #[test]
    fn test_generate_cert_produces_valid_pem() {
        let (key_pem, cert_pem) = generate_self_signed_cert("test-cn").unwrap();

        assert!(key_pem.contains("BEGIN PRIVATE KEY"));
        assert!(key_pem.contains("END PRIVATE KEY"));
        assert!(cert_pem.contains("BEGIN CERTIFICATE"));
        assert!(cert_pem.contains("END CERTIFICATE"));
    }

    #[test]
    fn test_generate_cert_different_each_time() {
        let (key1, _) = generate_self_signed_cert("test1").unwrap();
        let (key2, _) = generate_self_signed_cert("test2").unwrap();
        assert_ne!(key1, key2);
    }

    #[test]
    fn test_run_cmd_success() {
        let result = run_cmd("/bin/true", &[]);
        assert!(result.is_ok());
    }

    #[test]
    fn test_run_cmd_failure() {
        let result = run_cmd("/bin/false", &[]);
        assert!(result.is_err());
    }

    #[test]
    fn test_run_cmd_allow_failure_success() {
        assert!(run_cmd_allow_failure("/bin/true", &[]));
    }

    #[test]
    fn test_run_cmd_allow_failure_failure() {
        assert!(!run_cmd_allow_failure("/bin/false", &[]));
    }

    #[test]
    fn test_run_cmd_stdout_captures_output() {
        let output = run_cmd_stdout("/bin/echo", &["hello"]).unwrap();
        assert_eq!(output.trim(), "hello");
    }

    /// Create a mock postalias script in a tempdir.
    fn create_mock_postalias(base: &Path) {
        let mock_bin = base.join("usr/sbin");
        fs::create_dir_all(&mock_bin).unwrap();
        fs::write(mock_bin.join("postalias"), "#!/bin/sh\ntouch \"$1.db\"\n").unwrap();
        Command::new("/bin/chmod")
            .args(["+x", &mock_bin.join("postalias").to_string_lossy()])
            .status()
            .unwrap();
    }

    /// Test run_setup: creates directories, config, certs, alias file;
    /// writes correct config values; and is idempotent.
    ///
    /// Combined into one test because each run_setup call requires PATH
    /// manipulation (to find the mock postalias), and PATH is process-global.
    /// Running these as separate parallel tests causes races.
    #[test]
    fn test_run_setup() {
        let old_path = std::env::var("PATH").unwrap_or_default();

        // --- Part 1: creates directories and files ---
        let temp1 = tempfile::TempDir::new().unwrap();
        let base1 = temp1.path();
        create_mock_postalias(base1);
        unsafe {
            std::env::set_var(
                "PATH",
                format!("{}:{old_path}", base1.join("usr/sbin").display()),
            );
        }

        run_setup(base1, Some(8001), Some("localhost:8002".to_string())).unwrap();

        assert!(base1.join("etc/alias_sync").is_dir());
        assert!(base1.join("var/lib/alias_sync").is_dir());
        assert!(base1.join("etc/alias_sync/config.toml").exists());
        assert!(base1.join("etc/alias_sync/server.key").exists());
        assert!(base1.join("etc/alias_sync/server.crt").exists());
        assert!(base1.join("var/lib/alias_sync/auto_aliases").exists());

        // --- Part 2: writes correct config values ---
        let temp2 = tempfile::TempDir::new().unwrap();
        let base2 = temp2.path();
        create_mock_postalias(base2);
        unsafe {
            std::env::set_var(
                "PATH",
                format!("{}:{old_path}", base2.join("usr/sbin").display()),
            );
        }

        run_setup(base2, Some(9001), Some("peer.example.com:9002".to_string())).unwrap();

        let config = fs::read_to_string(base2.join("etc/alias_sync/config.toml")).unwrap();
        assert!(config.contains("listen_port = 9001"));
        assert!(config.contains("peer_address = \"peer.example.com:9002\""));

        // --- Part 3: idempotent (second run doesn't overwrite) ---
        // Re-use base1 which already has config/certs from part 1.
        unsafe {
            std::env::set_var(
                "PATH",
                format!("{}:{old_path}", base1.join("usr/sbin").display()),
            );
        }

        let config_before = fs::read_to_string(base1.join("etc/alias_sync/config.toml")).unwrap();
        let key_before = fs::read_to_string(base1.join("etc/alias_sync/server.key")).unwrap();

        run_setup(base1, Some(9999), Some("other:9999".to_string())).unwrap();

        let config_after = fs::read_to_string(base1.join("etc/alias_sync/config.toml")).unwrap();
        let key_after = fs::read_to_string(base1.join("etc/alias_sync/server.key")).unwrap();

        // Restore PATH before assertions.
        unsafe { std::env::set_var("PATH", &old_path) };

        assert_eq!(
            config_before, config_after,
            "config should not be overwritten"
        );
        assert_eq!(key_before, key_after, "key should not be overwritten");
    }
}
