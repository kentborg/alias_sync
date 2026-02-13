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
    ALIAS_FILE_PATH, CONFIG_DIR, DEFAULT_LISTEN_PORT, DEFAULT_PEER_ADDRESS, MAKEALIAS_ADDRESS,
    PEER_CERT, PKG_NAME, SERVER_CERT, SERVER_KEY, VAR_LIB_DIR,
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

        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&key_file)
                .with_context(|| format!("creating {}", key_file.display()))?;
            f.write_all(key_pem.as_bytes())
                .with_context(|| format!("writing {}", key_file.display()))?;
        }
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
        None if is_interactive => prompt_value("Listen port", DEFAULT_LISTEN_PORT)?,
        None => bail!("--listen-port is required in non-interactive mode"),
    };

    let addr = match peer_address {
        Some(a) => a,
        None if is_interactive => prompt_string("Peer address (host:port)", DEFAULT_PEER_ADDRESS)?,
        None => bail!("--peer-address is required in non-interactive mode"),
    };

    Ok((port, addr))
}

/// Prompt for a u16 value with a default.
fn prompt_value(label: &str, default: u16) -> Result<u16> {
    eprint!("{label} [{default}]: ");
    io::stderr().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    let input = input.trim();
    if input.is_empty() {
        Ok(default)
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

    let listen_port_env =
        std::env::var("LISTEN_PORT").unwrap_or_else(|_| DEFAULT_LISTEN_PORT.to_string());
    let peer_address_env =
        std::env::var("PEER_ADDRESS").unwrap_or_else(|_| DEFAULT_PEER_ADDRESS.to_string());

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

    // 6. Print remaining steps and pause so the admin reads them.
    eprintln!();
    eprintln!("=== {PKG_NAME}: remaining setup ===");
    eprintln!();
    eprintln!("1. Exchange certificates with peer server");
    eprintln!("   Copy this server's {CONFIG_DIR}/server.crt");
    eprintln!("   to the peer server as {CONFIG_DIR}/peer.crt,");
    eprintln!("   and vice versa.");
    eprintln!();
    eprintln!("   The daemon is running and will detect peer.crt");
    eprintln!("   automatically. No restart needed.");
    eprintln!();
    // Extract peer port for display (falls back to full address if no colon).
    let peer_port = peer_address_env
        .rsplit_once(':')
        .map_or(peer_address_env.as_str(), |(_, port)| port);
    let peer_host = peer_address_env
        .rsplit_once(':')
        .map_or(peer_address_env.as_str(), |(host, _)| host);

    eprintln!("2. Ensure both servers' ports are reachable");
    eprintln!();
    eprintln!("   THIS server listens on port {listen_port_env}.");
    eprintln!("   The peer ({peer_host}) must be able to connect here.");
    eprintln!("   -> open port {listen_port_env} inbound on this server.");
    eprintln!();
    eprintln!("   The PEER server listens on port {peer_port}.");
    eprintln!("   This server must be able to connect to {peer_address_env}.");
    eprintln!("   -> open port {peer_port} inbound on the peer server.");
    eprintln!();
    eprintln!("   Check on-host firewalls (ufw, nftables, etc.) and any");
    eprintln!("   NAT/router between the two servers.");
    eprintln!();
    eprintln!("3. Add users to the {PKG_NAME} group for CLI access:");
    eprintln!("   sudo adduser USERNAME {PKG_NAME}");
    eprintln!();
    eprintln!("4. Verify with: {PKG_NAME} status");
    eprintln!("   Run on both servers after completing all steps.");
    eprintln!("   If the peer is unreachable, check the firewall first.");
    eprintln!();

    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        eprint!("Press Enter to finish installation: ");
        io::stderr().flush()?;
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
    }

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
    if alias_maps.contains(alias_file_str.as_ref()) {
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
    if alias_database.contains(alias_file_str.as_ref()) {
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
    if transport_maps.contains("/etc/postfix/transport") {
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
    if std::io::stdin().is_terminal() {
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
    } else {
        eprintln!("Non-interactive mode: skipping Postfix configuration prompt.");
        eprintln!("Remember to make these changes manually.");
    }

    Ok(())
}

/// Strip file-based Postfix table type prefix (hash:, lmdb:, texthash:) from an entry.
///
/// Returns the path portion if the entry starts with a recognized file-based
/// type, or None if it's a non-file type or has no prefix.
fn strip_table_type(entry: &str) -> Option<&str> {
    entry
        .strip_prefix("hash:")
        .or_else(|| entry.strip_prefix("lmdb:"))
        .or_else(|| entry.strip_prefix("texthash:"))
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
        if let Some(path) = strip_table_type(entry)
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
    // Derive filename from the ALIAS_FILE_PATH constant.
    let alias_basename = ALIAS_FILE_PATH
        .rsplit_once('/')
        .map(|(_, name)| name)
        .unwrap_or(ALIAS_FILE_PATH);
    let alias_db = format!("{alias_basename}.db");
    let data_files = [alias_basename, alias_db.as_str()];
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
            if name_str.starts_with("staged.")
                || name_str.starts_with("sent.")
                || name_str == ".write_test"
            {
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
    if !command_exists("postconf") {
        return;
    }

    let alias_file_path = resolve_path(base_path, ALIAS_FILE_PATH);
    let alias_file_str = alias_file_path.to_string_lossy();

    eprintln!();
    eprintln!("=== Postfix cleanup suggested ===");
    eprintln!();

    // Check alias_maps.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "alias_maps"]) {
        let val = val.trim();
        if val.contains(alias_file_str.as_ref()) {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains(alias_file_str.as_ref()))
                .collect();
            eprintln!("  alias_maps currently: {val}");
            eprintln!("  Suggested:            {}", cleaned.join(", "));
            eprintln!();
        }
    }

    // Check alias_database.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "alias_database"]) {
        let val = val.trim();
        if val.contains(alias_file_str.as_ref()) {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains(alias_file_str.as_ref()))
                .collect();
            eprintln!("  alias_database currently: {val}");
            eprintln!("  Suggested:                {}", cleaned.join(", "));
            eprintln!();
        }
    }

    // Check transport_maps.
    if let Ok(val) = run_cmd_stdout("postconf", &["-h", "transport_maps"]) {
        let val = val.trim();
        if val.contains("/etc/postfix/transport") {
            let cleaned: Vec<&str> = val
                .split(',')
                .map(|s| s.trim())
                .filter(|s| !s.contains("/etc/postfix/transport"))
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
    // SAFETY: std::env::set_var is unsafe in Rust 2024 because concurrent
    // getenv/setenv is UB. This is called early in main(), before any threads
    // are spawned, so no concurrent access is possible.
    unsafe { std::env::set_var("PATH", &new_path) };
}

// ── Tests ────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "installation_tests.rs"]
mod tests;
