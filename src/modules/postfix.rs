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
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    // ── check_alias_in_maps tests (pure logic, no external commands) ──

    /// Create a temp directory with alias files for testing.
    fn setup_alias_files(dir: &Path) {
        // /etc/aliases with some entries
        let etc_dir = dir.join("etc");
        fs::create_dir_all(&etc_dir).unwrap();
        fs::write(
            etc_dir.join("aliases"),
            "# System aliases\n\
             postmaster: root\n\
             abuse: root\n\
             webmaster: admin\n",
        )
        .unwrap();

        // A second alias file
        let extra_dir = dir.join("etc/postfix");
        fs::create_dir_all(&extra_dir).unwrap();
        fs::write(
            extra_dir.join("local_aliases"),
            "# Local aliases\n\
             info: reception@example.com\n\
             sales: sales-team@example.com\n",
        )
        .unwrap();
    }

    #[test]
    fn finds_alias_in_external_file() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result =
            check_alias_in_maps("postmaster", "hash:/etc/aliases", &managed, temp.path()).unwrap();

        assert!(result, "should find 'postmaster' in /etc/aliases");
    }

    #[test]
    fn does_not_find_missing_alias() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result =
            check_alias_in_maps("nonexistent", "hash:/etc/aliases", &managed, temp.path()).unwrap();

        assert!(!result, "should not find 'nonexistent'");
    }

    #[test]
    fn skips_managed_file() {
        let temp = TempDir::new().unwrap();
        let managed_dir = temp.path().join("var/lib/alias_sync");
        fs::create_dir_all(&managed_dir).unwrap();
        fs::write(
            managed_dir.join("auto_aliases"),
            "existing-alias: user@example.com\n",
        )
        .unwrap();

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result = check_alias_in_maps(
            "existing-alias",
            "hash:/var/lib/alias_sync/auto_aliases",
            &managed,
            temp.path(),
        )
        .unwrap();

        assert!(!result, "should skip the managed file");
    }

    #[test]
    fn searches_multiple_files() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result = check_alias_in_maps(
            "sales",
            "hash:/etc/aliases, hash:/etc/postfix/local_aliases",
            &managed,
            temp.path(),
        )
        .unwrap();

        assert!(result, "should find 'sales' in second file");
    }

    #[test]
    fn case_insensitive_alias_match() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result =
            check_alias_in_maps("Postmaster", "hash:/etc/aliases", &managed, temp.path()).unwrap();

        assert!(result, "alias lookup should be case-insensitive");
    }

    #[test]
    fn skips_nonfile_types() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        // ldap and nis types should be skipped even if they match file paths.
        let result = check_alias_in_maps(
            "postmaster",
            "ldap:/etc/aliases, nis:/etc/aliases",
            &managed,
            temp.path(),
        )
        .unwrap();

        assert!(!result, "should skip non-file types");
    }

    #[test]
    fn skips_missing_files_silently() {
        let temp = TempDir::new().unwrap();

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result = check_alias_in_maps(
            "anything",
            "hash:/etc/nonexistent_aliases",
            &managed,
            temp.path(),
        )
        .unwrap();

        assert!(!result, "should silently skip missing files");
    }

    #[test]
    fn handles_empty_alias_maps() {
        let temp = TempDir::new().unwrap();
        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result = check_alias_in_maps("anything", "", &managed, temp.path()).unwrap();

        assert!(!result, "empty alias_maps should return false");
    }

    #[test]
    fn skips_comment_and_blank_lines() {
        let temp = TempDir::new().unwrap();
        let etc_dir = temp.path().join("etc");
        fs::create_dir_all(&etc_dir).unwrap();
        fs::write(
            etc_dir.join("aliases"),
            "# comment mentioning target:\n\
             \n\
             # target: should be ignored\n\
             other: user@example.com\n",
        )
        .unwrap();

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        let result =
            check_alias_in_maps("target", "hash:/etc/aliases", &managed, temp.path()).unwrap();

        assert!(!result, "should not match comments or blank lines");
    }

    #[test]
    fn handles_entries_without_type_prefix() {
        let temp = TempDir::new().unwrap();
        setup_alias_files(temp.path());

        let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
        // Entry without type prefix defaults to hash.
        let result =
            check_alias_in_maps("postmaster", "/etc/aliases", &managed, temp.path()).unwrap();

        // Without a type prefix, the entire string is treated as path.
        // Since there's no colon to split on, the type defaults to "hash"
        // and the whole entry is the path.
        assert!(result, "should treat unprefixed entries as hash type");
    }

    // ── PostfixError display tests ──

    #[test]
    fn error_display_command_failed() {
        let err = PostfixError::CommandFailed {
            command: "postalias /tmp/test".into(),
            code: 1,
            stderr: "file not found".into(),
        };
        let msg = err.to_string();
        assert!(msg.contains("postalias"));
        assert!(msg.contains("1"));
        assert!(msg.contains("file not found"));
    }

    #[test]
    fn error_display_execution_error() {
        let err = PostfixError::ExecutionError {
            command: "postalias".into(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "not found"),
        };
        let msg = err.to_string();
        assert!(msg.contains("postalias"));
    }

    // ── Integration test with mock commands (combined to avoid PATH races) ──

    /// Integration test using mock commands via direct paths.
    ///
    /// Does NOT modify PATH (which would race with installation.rs tests).
    /// Instead, invokes mock commands directly by their full filesystem path
    /// and verifies the same behavior that the production wrappers provide.
    #[test]
    fn mock_command_direct_invocation() {
        use crate::modules::constants::DEBUG_BASE_PATH_A;

        let base = match std::fs::canonicalize(DEBUG_BASE_PATH_A) {
            Ok(p) => p,
            Err(_) => {
                eprintln!(
                    "skipping: debug filesystem not set up \
                     (run `cargo run --bin mock_commands -- setup`)"
                );
                return;
            }
        };

        if !base.join("usr/sbin/postconf").exists() {
            eprintln!("skipping: mock commands not installed in debug filesystem");
            return;
        }

        // postconf: invoke directly and verify output.
        let output = Command::new(base.join("usr/sbin/postconf"))
            .args(["-h", "alias_maps"])
            .env("ALIAS_SYNC_BASE_PATH", base.as_os_str())
            .output()
            .unwrap();
        assert!(output.status.success(), "postconf should succeed");
        let alias_maps = String::from_utf8_lossy(&output.stdout);
        assert!(
            !alias_maps.trim().is_empty(),
            "postconf should return a value for alias_maps"
        );

        // postalias: invoke directly on the alias file.
        let alias_file = base.join("var/lib/alias_sync/auto_aliases");
        if alias_file.exists() {
            let status = Command::new(base.join("usr/sbin/postalias"))
                .arg(alias_file.as_os_str())
                .env("ALIAS_SYNC_BASE_PATH", base.as_os_str())
                .status()
                .unwrap();
            assert!(status.success(), "postalias should succeed");
        }

        // sendmail: invoke directly with a message on stdin.
        let msg = "To: test@example.com\nFrom: sender@example.com\nSubject: Test\n\nHello\n";
        let mut child = Command::new(base.join("usr/sbin/sendmail"))
            .arg("-t")
            .stdin(Stdio::piped())
            .env("ALIAS_SYNC_BASE_PATH", base.as_os_str())
            .spawn()
            .unwrap();
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(msg.as_bytes()).unwrap();
        }
        let status = child.wait().unwrap();
        assert!(status.success(), "sendmail should succeed");

        // Verify the mock captured the message.
        let mail_dir = base.join("var/lib/alias_sync/mock_mail");
        if mail_dir.exists() {
            let has_mail = fs::read_dir(&mail_dir).unwrap().any(|e| e.is_ok());
            assert!(has_mail, "mock sendmail should have captured a message");
        }

        // postfix reload: invoke directly.
        let status = Command::new(base.join("usr/sbin/postfix"))
            .arg("reload")
            .env("ALIAS_SYNC_BASE_PATH", base.as_os_str())
            .status()
            .unwrap();
        assert!(status.success(), "postfix reload should succeed");
    }
}
