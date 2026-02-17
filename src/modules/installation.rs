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
    ALIAS_FILE_PATH, CONFIG_DIR, DEFAULT_LISTEN_PORT, DEFAULT_PEER_ADDRESS, PEER_CERT, PKG_NAME,
    SERVER_CERT, SERVER_KEY, VAR_LIB_DIR,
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

    // 4. Enable and start service.
    let service_name = format!("{PKG_NAME}.service");
    run_cmd("systemctl", &["daemon-reload"])?;
    run_cmd("systemctl", &["enable", &service_name])?;
    run_cmd("systemctl", &["start", &service_name])?;

    // 5. Print remaining steps (configure-postfix first, most important).
    eprintln!();
    eprintln!("=== {PKG_NAME}: remaining setup ===");
    eprintln!();
    eprintln!("1. Configure Postfix");
    eprintln!("   sudo {PKG_NAME} configure-postfix");
    eprintln!();
    eprintln!("   This shows what will change and asks before applying.");
    eprintln!("   Also add the alias_handler block to /etc/postfix/master.cf");
    eprintln!("   (see docs/installation.md for the exact lines).");
    eprintln!();
    // Show the Postfix report inline so the admin can see
    // what configure-postfix will do.
    postfix_install_report(base_path);
    eprintln!("2. Exchange certificates with peer server");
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

    eprintln!("3. Ensure both servers' ports are reachable");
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
    eprintln!("4. Add users to the {PKG_NAME} group for CLI access:");
    eprintln!("   sudo adduser USERNAME {PKG_NAME}");
    eprintln!();
    eprintln!("5. Verify with: {PKG_NAME} status");
    eprintln!("   Run on both servers after completing all steps.");
    eprintln!("   If the peer is unreachable, check the firewall first.");
    eprintln!();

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

/// Show Postfix configuration report during first install and direct admin
/// to run `configure-postfix` to apply changes.
fn postfix_install_report(base_path: &Path) {
    eprintln!();

    // Try to build and print the report. If postconf isn't available, just
    // tell the admin to run configure-postfix later.
    match super::configure_postfix::build_report(base_path) {
        Ok(report) => {
            super::configure_postfix::print_report(&report);
        }
        Err(e) => {
            eprintln!("Could not query Postfix configuration: {e}");
        }
    }

    eprintln!();
    eprintln!("To apply Postfix configuration changes, run:");
    eprintln!("  sudo {PKG_NAME} configure-postfix");
    eprintln!();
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

    // 1. Postfix cleanup FIRST: tell Postfix to stop referencing our
    //    files before we delete them. Otherwise mail arriving between
    //    file deletion and Postfix reload would hit missing .db files.
    if command_exists("postconf")
        && let Err(e) = super::configure_postfix::remove_postfix_config(base_path)
    {
        log::error!("Postfix cleanup failed: {e}");
    }

    // 2. Remove config files.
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

    // 3. Remove data files.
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

    // 4. Remove service user and group.
    run_cmd_allow_failure("deluser", &["--quiet", "--system", PKG_NAME]);
    run_cmd_allow_failure("delgroup", &["--quiet", "--system", PKG_NAME]);

    Ok(())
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
