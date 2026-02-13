#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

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
    let result = check_alias_in_maps("target", "hash:/etc/aliases", &managed, temp.path()).unwrap();

    assert!(!result, "should not match comments or blank lines");
}

#[test]
fn handles_entries_without_type_prefix() {
    let temp = TempDir::new().unwrap();
    setup_alias_files(temp.path());

    let managed = temp.path().join("var/lib/alias_sync/auto_aliases");
    // Entry without type prefix defaults to hash.
    let result = check_alias_in_maps("postmaster", "/etc/aliases", &managed, temp.path()).unwrap();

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
#[cfg(debug_assertions)]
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
