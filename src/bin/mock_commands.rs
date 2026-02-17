//! Multi-call binary simulating Postfix tools and system commands.
//!
//! Dispatches on argv\[0\] via symlinks. Used in debug and testing
//! environments. Never included in the .deb package.
//!
//! Every invocation is logged to `{base_path}/var/log/mock_commands.log`.
//! Console output mimics the real commands (silent where they are silent,
//! matching messages where they print).

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use alias_sync::modules::constants::{BASE_PATH_ENV, VAR_LIB_DIR};
#[cfg(debug_assertions)]
use alias_sync::modules::constants::{DEBUG_BASE_PATH_A, DEBUG_BASE_PATH_B};

/// Relative path (under base_path) for the invocation log.
const LOG_PATH: &str = "var/log/mock_commands.log";

/// Relative path (under base_path) for the mock passwd file.
const PASSWD_PATH: &str = "etc/passwd";

/// Relative path (under base_path) for the optional mock postconf config.
const POSTCONF_CONFIG_PATH: &str = "etc/postfix/mock_postconf.toml";

/// Subdirectory (under VAR_LIB_DIR) for captured e-mail messages.
const MOCK_MAIL_DIR: &str = "mock_mail";

// ── Entry point ──────────────────────────────────────────────────────

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("mock_commands: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| String::from("mock_commands"));

    let name = PathBuf::from(&argv0);
    let name = name
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mock_commands");

    // Direct invocation (not via symlink).
    if name == "mock_commands" {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let subcommand = args.first().map(|s| s.as_str());
        return match subcommand {
            Some("setup") => setup_debug_trees(),
            _ => {
                print_usage();
                Ok(ExitCode::SUCCESS)
            }
        };
    }

    let base_path = PathBuf::from(
        std::env::var(BASE_PATH_ENV)
            .with_context(|| format!("mock commands require {BASE_PATH_ENV} to be set"))?,
    );

    let args: Vec<String> = std::env::args().skip(1).collect();

    // Log every invocation (best-effort; don't fail the command if logging fails).
    if let Err(e) = log_invocation(&base_path, name, &args) {
        eprintln!("mock_commands: warning: could not log invocation: {e}");
    }

    match name {
        "sendmail" => mock_sendmail(&base_path),
        "postconf" => mock_postconf(&base_path, &args),
        "postalias" => mock_rebuild_db(&args),
        "postmap" => mock_rebuild_db(&args),
        "postfix" => mock_postfix(&args),
        "adduser" => mock_adduser(&base_path, &args),
        "deluser" => mock_deluser(&base_path, &args),
        "delgroup" => mock_delgroup(&args),
        "getent" => mock_getent(&base_path, &args),
        "chown" => mock_chown(&args),
        "chmod" => mock_chmod(&args),
        "systemctl" => mock_systemctl(&args),
        "ldconfig" => mock_ldconfig(&args),
        "start-stop-daemon" => mock_start_stop_daemon(&args),
        _ => bail!("unknown command: {name}"),
    }
}

fn print_usage() {
    eprintln!("mock_commands: multi-call binary for debug/testing environments");
    eprintln!();
    eprintln!("Usage:");
    eprintln!("  mock_commands setup   Create debug filesystem trees with symlinks");
    eprintln!();
    eprintln!("Or link/rename this binary to a supported command name:");
    eprintln!("  sendmail   postconf   postalias   postmap   postfix");
    eprintln!("  adduser    deluser    delgroup    getent    chown     chmod");
    eprintln!("  systemctl  ldconfig   start-stop-daemon");
    eprintln!();
    eprintln!("Symlinked commands require {BASE_PATH_ENV} environment variable.");
}

// ── Setup ────────────────────────────────────────────────────────────

/// Commands that live under usr/sbin/ in the debug filesystem.
#[cfg(debug_assertions)]
const SBIN_COMMANDS: &[&str] = &[
    "sendmail",
    "postalias",
    "postconf",
    "postmap",
    "postfix",
    "adduser",
    "deluser",
    "delgroup",
    "systemctl",
    "ldconfig",
    "start-stop-daemon",
];

/// Commands that live under usr/bin/ in the debug filesystem.
#[cfg(debug_assertions)]
const BIN_COMMANDS: &[&str] = &["getent", "chown", "chmod"];

/// Relative directories to create under each debug base path.
#[cfg(debug_assertions)]
const SETUP_DIRS: &[&str] = &[
    "usr/sbin",
    "usr/bin",
    "var/log",
    "var/lib/alias_sync/mock_mail",
    "etc/postfix",
];

/// Create debug filesystem trees with symlinks pointing to this binary.
///
/// Only available in debug builds (the debug base paths are
/// compile-time constants gated on `cfg(debug_assertions)`).
#[cfg(debug_assertions)]
fn setup_debug_trees() -> Result<ExitCode> {
    let mock_binary = std::env::current_exe().context("determining mock_commands binary path")?;

    for base_str in [DEBUG_BASE_PATH_A, DEBUG_BASE_PATH_B] {
        let base = PathBuf::from(base_str);

        // Create directories.
        for dir in SETUP_DIRS {
            let path = base.join(dir);
            fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
        }

        // Touch etc/passwd (create if missing, leave alone if present).
        let passwd = base.join(PASSWD_PATH);
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&passwd)
            .with_context(|| format!("touching {}", passwd.display()))?;

        // Create etc/postfix/transport dummy file (if missing).
        let transport = base.join("etc/postfix/transport");
        if !transport.exists() {
            fs::write(&transport, "# Mock transport file for testing\n")
                .with_context(|| format!("creating {}", transport.display()))?;
        }

        // Create symlinks in usr/sbin/.
        for cmd in SBIN_COMMANDS {
            create_symlink(&mock_binary, &base.join("usr/sbin").join(cmd))?;
        }

        // Create symlinks in usr/bin/.
        for cmd in BIN_COMMANDS {
            create_symlink(&mock_binary, &base.join("usr/bin").join(cmd))?;
        }

        eprintln!("  Setup complete: {base_str}");
    }

    eprintln!("Mock commands ready.");
    Ok(ExitCode::SUCCESS)
}

#[cfg(not(debug_assertions))]
fn setup_debug_trees() -> Result<ExitCode> {
    bail!("mock_commands setup is only available in debug builds");
}

/// Create (or replace) a symlink at `link` pointing to `target`.
#[cfg(debug_assertions)]
fn create_symlink(target: &Path, link: &Path) -> Result<()> {
    // Remove existing symlink/file so ln doesn't fail.
    if link.exists() || link.symlink_metadata().is_ok() {
        fs::remove_file(link).with_context(|| format!("removing old {}", link.display()))?;
    }

    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("creating symlink {}", link.display()))?;

    Ok(())
}

// ── Logging ──────────────────────────────────────────────────────────

fn epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_invocation(base_path: &Path, command: &str, args: &[String]) -> Result<()> {
    let log_file = base_path.join(LOG_PATH);

    if let Some(parent) = log_file.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating log directory {}", parent.display()))?;
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_file)
        .with_context(|| format!("opening {}", log_file.display()))?;

    let ts = epoch_secs();
    let args_str = args.join(" ");
    writeln!(file, "[{ts}] {command} {args_str}")
        .with_context(|| format!("writing to {}", log_file.display()))?;

    Ok(())
}

// ── sendmail ─────────────────────────────────────────────────────────

fn mock_sendmail(base_path: &Path) -> Result<ExitCode> {
    // Read entire message from stdin.
    let mut message = Vec::new();
    io::stdin()
        .read_to_end(&mut message)
        .context("reading stdin")?;

    // Write to spool directory.
    let spool_dir = base_path
        .join(VAR_LIB_DIR.strip_prefix('/').unwrap_or(VAR_LIB_DIR))
        .join(MOCK_MAIL_DIR);

    fs::create_dir_all(&spool_dir).with_context(|| format!("creating {}", spool_dir.display()))?;

    let filename = format!("{}_{}.eml", epoch_secs(), std::process::id());
    let path = spool_dir.join(&filename);
    fs::write(&path, &message).with_context(|| format!("writing {}", path.display()))?;

    // Silent on console (like real sendmail).
    Ok(ExitCode::SUCCESS)
}

// ── postconf ─────────────────────────────────────────────────────────

/// Optional TOML file for overriding postconf defaults in tests.
#[derive(Debug, Deserialize)]
struct MockPostconfConfig {
    #[serde(flatten)]
    values: HashMap<String, String>,
}

fn mock_postconf(base_path: &Path, args: &[String]) -> Result<ExitCode> {
    // Check for read mode: postconf -h <parameter>
    let read_param = args
        .windows(2)
        .find(|w| w.first().map(|s| s.as_str() == "-h").unwrap_or(false))
        .and_then(|w| w.get(1))
        .map(|s| s.as_str());

    if let Some(param) = read_param {
        // Read mode: query a parameter value.
        let config_path = base_path.join(POSTCONF_CONFIG_PATH);
        let value = if config_path.exists() {
            let contents = fs::read_to_string(&config_path)
                .with_context(|| config_path.display().to_string())?;
            let config: MockPostconfConfig =
                toml::from_str(&contents).with_context(|| config_path.display().to_string())?;
            config.values.get(param).cloned().unwrap_or_default()
        } else {
            default_postconf_value(param).to_string()
        };

        println!("{value}");
        return Ok(ExitCode::SUCCESS);
    }

    // Check for write mode: postconf "param = value" (no -h flag).
    // The argument is "param = value" as a single string.
    let write_arg = args.iter().find(|a| a.contains('='));

    if let Some(assignment) = write_arg {
        let (param, value) = assignment
            .split_once('=')
            .context("mock postconf: invalid assignment")?;
        let param = param.trim();
        let value = value.trim();

        // Read existing config, update, write back.
        let config_path = base_path.join(POSTCONF_CONFIG_PATH);
        let mut values: HashMap<String, String> = if config_path.exists() {
            let contents = fs::read_to_string(&config_path)
                .with_context(|| config_path.display().to_string())?;
            let config: MockPostconfConfig =
                toml::from_str(&contents).with_context(|| config_path.display().to_string())?;
            config.values
        } else {
            HashMap::new()
        };

        values.insert(param.to_string(), value.to_string());

        // Write back as TOML.
        if let Some(parent) = config_path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let toml_str = toml::to_string(&values).context("serializing mock_postconf.toml")?;
        fs::write(&config_path, toml_str)
            .with_context(|| format!("writing {}", config_path.display()))?;

        return Ok(ExitCode::SUCCESS);
    }

    bail!("mock postconf: expected -h <parameter> or <param>=<value>")
}

fn default_postconf_value(param: &str) -> &str {
    match param {
        "alias_maps" => "hash:/etc/aliases",
        "alias_database" => "hash:/etc/aliases",
        "transport_maps" => "",
        "mydestination" => "mail.example.com, example.com, localhost",
        "myhostname" => "mail.example.com",
        _ => "",
    }
}

// ── postalias / postmap ──────────────────────────────────────────────

fn mock_rebuild_db(args: &[String]) -> Result<ExitCode> {
    // First non-flag argument is the file path.
    let path_str = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .context("mock postalias/postmap: expected a file path argument")?;

    let path = Path::new(path_str);
    if !path.exists() {
        eprintln!("postalias: fatal: open {path_str}: No such file or directory");
        return Ok(ExitCode::FAILURE);
    }

    // Create or touch the .db file.
    let db_path = PathBuf::from(format!("{path_str}.db"));
    OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&db_path)
        .with_context(|| format!("creating {}", db_path.display()))?;

    Ok(ExitCode::SUCCESS)
}

// ── postfix ──────────────────────────────────────────────────────────

fn mock_postfix(args: &[String]) -> Result<ExitCode> {
    let action = args.first().map(|s| s.as_str()).unwrap_or("");

    if action == "reload" {
        println!("postfix/postfix-script: refreshing the Postfix mail system");
    }
    // Other actions silently succeed.
    Ok(ExitCode::SUCCESS)
}

// ── adduser ──────────────────────────────────────────────────────────

fn mock_adduser(base_path: &Path, args: &[String]) -> Result<ExitCode> {
    if !args.iter().any(|a| a == "--system") {
        bail!("mock adduser: --system flag required");
    }

    // Username is the last positional argument (not a flag and not a
    // value following --home).
    let username = find_adduser_username(args).context("mock adduser: could not find username")?;

    // Parse --home value if provided; default to /nonexistent.
    let home = args
        .windows(2)
        .find(|w| w.first().map(|s| s.as_str() == "--home").unwrap_or(false))
        .and_then(|w| w.get(1))
        .map(|s| s.as_str())
        .unwrap_or("/nonexistent");

    // Append to mock passwd.
    let passwd_path = base_path.join(PASSWD_PATH);
    let entry = format!("{username}:x:999:999::{home}:/usr/sbin/nologin\n");
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&passwd_path)
        .with_context(|| format!("opening {}", passwd_path.display()))?;
    file.write_all(entry.as_bytes())?;

    // Print output matching real adduser.
    println!("Adding system user '{username}' (UID 999) ...");
    println!("Adding new group '{username}' (GID 999) ...");
    println!("Adding new user '{username}' (UID 999) with group '{username}' ...");

    Ok(ExitCode::SUCCESS)
}

/// Extract the username from adduser arguments.
///
/// The username is the last argument that is not a flag (--something)
/// and not a value attached to --home.
fn find_adduser_username(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    let mut last_positional = None;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "--home" {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        last_positional = Some(arg.clone());
    }
    last_positional
}

// ── deluser ──────────────────────────────────────────────────────────

fn mock_deluser(base_path: &Path, args: &[String]) -> Result<ExitCode> {
    if !args.iter().any(|a| a == "--system") {
        bail!("mock deluser: --system flag required");
    }

    let username = args
        .iter()
        .rev()
        .find(|a| !a.starts_with('-'))
        .context("mock deluser: expected a username")?;

    let passwd_path = base_path.join(PASSWD_PATH);
    if !passwd_path.exists() {
        // Nothing to remove.
        return Ok(ExitCode::SUCCESS);
    }

    let contents =
        fs::read_to_string(&passwd_path).with_context(|| passwd_path.display().to_string())?;

    let prefix = format!("{username}:");
    let filtered: Vec<&str> = contents
        .lines()
        .filter(|line| !line.starts_with(&prefix))
        .collect();

    let mut output = filtered.join("\n");
    if !output.is_empty() {
        output.push('\n');
    }

    fs::write(&passwd_path, output).with_context(|| passwd_path.display().to_string())?;

    Ok(ExitCode::SUCCESS)
}

// ── delgroup ─────────────────────────────────────────────────────────

fn mock_delgroup(_args: &[String]) -> Result<ExitCode> {
    // Real delgroup is silent on success.
    Ok(ExitCode::SUCCESS)
}

// ── getent ───────────────────────────────────────────────────────────

fn mock_getent(base_path: &Path, args: &[String]) -> Result<ExitCode> {
    // Expect: getent passwd <username>
    let database = args.first().map(|s| s.as_str()).unwrap_or("");
    if database != "passwd" {
        bail!("mock getent: only 'passwd' database is supported");
    }

    let username = args
        .get(1)
        .context("mock getent: expected a username argument")?;

    let passwd_path = base_path.join(PASSWD_PATH);
    if !passwd_path.exists() {
        // No passwd file means user not found.
        return Ok(ExitCode::from(2));
    }

    let file = fs::File::open(&passwd_path).with_context(|| passwd_path.display().to_string())?;
    let reader = io::BufReader::new(file);
    let prefix = format!("{username}:");

    for line in reader.lines() {
        let line = line?;
        if line.starts_with(&prefix) {
            println!("{line}");
            return Ok(ExitCode::SUCCESS);
        }
    }

    // Not found — exit 2, matching real getent behavior.
    Ok(ExitCode::from(2))
}

// ── chown ────────────────────────────────────────────────────────────

fn mock_chown(args: &[String]) -> Result<ExitCode> {
    // Expect: chown [-R] owner:group path [path ...]
    // Validate that the path(s) exist.
    let mut found_owner = false;
    for arg in args {
        if arg.starts_with('-') {
            continue;
        }
        if !found_owner {
            // First positional is owner:group.
            found_owner = true;
            continue;
        }
        // Remaining positionals are paths.
        if !Path::new(arg).exists() {
            eprintln!("chown: cannot access '{arg}': No such file or directory");
            return Ok(ExitCode::FAILURE);
        }
    }

    if !found_owner {
        bail!("mock chown: expected owner:group and path arguments");
    }

    // Silent on console (like real chown).
    Ok(ExitCode::SUCCESS)
}

// ── chmod ────────────────────────────────────────────────────────────

fn mock_chmod(args: &[String]) -> Result<ExitCode> {
    // Delegate to the real chmod via absolute path to avoid recursion.
    let status = Command::new("/bin/chmod")
        .args(args)
        .status()
        .context("mock chmod: failed to run /bin/chmod")?;

    let code = status
        .code()
        .map(|c| {
            // ExitCode::from takes u8; clamp to 0..255.
            #[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
            let byte = (c & 0xFF) as u8;
            ExitCode::from(byte)
        })
        .unwrap_or(ExitCode::FAILURE);

    Ok(code)
}

// ── systemctl ────────────────────────────────────────────────────────

fn mock_systemctl(args: &[String]) -> Result<ExitCode> {
    let action = args.first().map(|s| s.as_str()).unwrap_or("");
    let service = args.get(1).map(|s| s.as_str()).unwrap_or("");

    match action {
        "enable" => {
            println!(
                "Created symlink /etc/systemd/system/multi-user.target.wants/{service} \
                 -> /lib/systemd/system/{service}."
            );
            Ok(ExitCode::SUCCESS)
        }
        "is-active" => {
            println!("inactive");
            Ok(ExitCode::from(3))
        }
        "daemon-reload" | "disable" | "start" | "stop" | "restart" => {
            // Silent on success (matching real systemctl).
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            bail!("mock systemctl: unknown action '{action}'");
        }
    }
}

/// dpkg calls ldconfig after unpacking shared libraries. No-op for us.
fn mock_ldconfig(_args: &[String]) -> Result<ExitCode> {
    Ok(ExitCode::SUCCESS)
}

/// dpkg uses start-stop-daemon internally. No-op for us.
fn mock_start_stop_daemon(_args: &[String]) -> Result<ExitCode> {
    Ok(ExitCode::SUCCESS)
}
