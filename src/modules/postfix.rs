//! Postfix tool invocation (postconf, postalias, sendmail) and output parsing.
//!
//! Wraps Postfix command-line tools for runtime use. All commands are
//! found via PATH (main.rs prepends `{base_path}/usr/sbin`).
//!
//! Also implements Stage 1 conflict detection: checking external alias
//! files for an existing alias name before acquiring the sync lock.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::runtime_config::resolve_path;

/// Errors from Postfix command invocations and alias file checks.
#[derive(Debug, thiserror::Error)]
pub enum PostfixError {
    #[error("{command} failed (exit {code}): {stderr}")]
    CommandFailed {
        command: String,
        code: i32,
        stderr: String,
    },

    #[error("{command} terminated by signal")]
    CommandSignaled { command: String },

    #[error("failed to execute {command}: {source}")]
    ExecutionError {
        command: String,
        source: std::io::Error,
    },

    #[error("failed to read {path}: {source}")]
    FileReadError {
        path: String,
        source: std::io::Error,
    },
}

/// Run `postalias` on the given alias file to rebuild its `.db` lookup table.
pub fn run_postalias(alias_file: &Path) -> Result<(), PostfixError> {
    run_command("postalias", &[alias_file.to_string_lossy().as_ref()])
}

/// Run `postmap` on the given file to rebuild its `.db` lookup table.
pub fn run_postmap(file: &Path) -> Result<(), PostfixError> {
    run_command("postmap", &[file.to_string_lossy().as_ref()])
}

/// Tell Postfix to reload its configuration.
pub fn reload_postfix() -> Result<(), PostfixError> {
    run_command("postfix", &["reload"])
}

/// Send an e-mail by piping a complete RFC 5322 message to `sendmail -t`.
///
/// The message must contain To/From/Subject headers. The `-t` flag tells
/// sendmail to extract recipients from the headers.
pub fn send_mail(message: &str) -> Result<(), PostfixError> {
    let mut child = Command::new("sendmail")
        .arg("-t")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PostfixError::ExecutionError {
            command: "sendmail -t".into(),
            source: e,
        })?;

    // Take stdin, write the message, then drop to signal EOF.
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(message.as_bytes())
            .map_err(|e| PostfixError::ExecutionError {
                command: "sendmail -t".into(),
                source: e,
            })?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| PostfixError::ExecutionError {
            command: "sendmail -t".into(),
            source: e,
        })?;

    if !output.status.success() {
        let code = output.status.code().ok_or(PostfixError::CommandSignaled {
            command: "sendmail -t".into(),
        })?;
        return Err(PostfixError::CommandFailed {
            command: "sendmail -t".into(),
            code,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }

    Ok(())
}

/// Query a Postfix configuration parameter via `postconf -h`.
pub fn query_postconf(parameter: &str) -> Result<String, PostfixError> {
    let output = Command::new("postconf")
        .args(["-h", parameter])
        .output()
        .map_err(|e| PostfixError::ExecutionError {
            command: format!("postconf -h {parameter}"),
            source: e,
        })?;

    if !output.status.success() {
        let code = output.status.code().ok_or(PostfixError::CommandSignaled {
            command: format!("postconf -h {parameter}"),
        })?;
        return Err(PostfixError::CommandFailed {
            command: format!("postconf -h {parameter}"),
            code,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Check whether an alias name exists in any external alias file.
///
/// Queries `postconf -h alias_maps` for the list of alias sources,
/// skips non-file types (ldap, nis, etc.) and the managed file,
/// then reads each remaining file looking for `alias_name:` at the
/// start of a line (case-insensitive).
pub fn alias_exists_in_external_maps(
    alias_name: &str,
    managed_file: &Path,
    base_path: &Path,
) -> Result<bool, PostfixError> {
    let alias_maps = query_postconf("alias_maps")?;
    check_alias_in_maps(alias_name, &alias_maps, managed_file, base_path)
}

// ── Internal helpers ─────────────────────────────────────────────────

/// File-based alias_maps types that can be checked for conflicts.
const FILE_BASED_TYPES: &[&str] = &["hash", "lmdb", "texthash", "btree", "cdb", "dbm", "sdbm"];

/// Check alias files from a parsed `alias_maps` value.
///
/// Extracted from [`alias_exists_in_external_maps`] so the parsing and
/// file-checking logic can be tested without needing mock postconf.
fn check_alias_in_maps(
    alias_name: &str,
    alias_maps_value: &str,
    managed_file: &Path,
    base_path: &Path,
) -> Result<bool, PostfixError> {
    let needle = format!("{}:", alias_name);

    for entry in alias_maps_value.split(',') {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }

        // Parse "type:path" — note that the path itself may contain ':'
        // (unlikely for alias files but handle gracefully).
        let (map_type, path_str) = if let Some((t, p)) = entry.split_once(':') {
            (t.trim(), p.trim())
        } else {
            // No type prefix; Postfix default is "hash".
            ("hash", entry)
        };

        // Skip non-file-based types.
        if !FILE_BASED_TYPES
            .iter()
            .any(|t| map_type.eq_ignore_ascii_case(t))
        {
            log::debug!("skipping non-file alias map: {entry}");
            continue;
        }

        let resolved = resolve_path(base_path, path_str);

        // Skip the managed file.
        if resolved == managed_file {
            continue;
        }

        // Read the file; if it doesn't exist, skip silently.
        let contents = match std::fs::read_to_string(&resolved) {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(PostfixError::FileReadError {
                    path: resolved.display().to_string(),
                    source: e,
                });
            }
        };

        for line in contents.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') || trimmed.is_empty() {
                continue;
            }
            if trimmed
                .get(..needle.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&needle))
            {
                log::info!(
                    "alias '{}' found in external map: {}",
                    alias_name,
                    resolved.display()
                );
                return Ok(true);
            }
        }
    }

    Ok(false)
}

/// Run a command and check for success.
fn run_command(program: &str, args: &[&str]) -> Result<(), PostfixError> {
    let output =
        Command::new(program)
            .args(args)
            .output()
            .map_err(|e| PostfixError::ExecutionError {
                command: format!("{} {}", program, args.join(" ")),
                source: e,
            })?;

    if !output.status.success() {
        let cmd = format!("{} {}", program, args.join(" "));
        let code = output.status.code().ok_or(PostfixError::CommandSignaled {
            command: cmd.clone(),
        })?;
        log::error!(
            "{} failed (exit {}): {}",
            cmd,
            code,
            String::from_utf8_lossy(&output.stderr)
        );
        return Err(PostfixError::CommandFailed {
            command: cmd,
            code,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        });
    }

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
#[path = "postfix_tests.rs"]
mod tests;
