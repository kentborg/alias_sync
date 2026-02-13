# Pre-Run Audit Findings

Date: 2026-02-13

Two-part audit: (1) mock command fidelity and (2) dry-run walkthrough
of the two critical paths (installation and e-mail pipe/sync).

---

# Part 1: Mock Command Fidelity Audit

Identify cases where mock commands used in testing diverge from real
tool behavior in ways that could cause first-run failures on real
hardware (Raspberry Pi 4 running Debian/Raspberry Pi OS).

## HIGH Risk — Real first-run concerns

### 1. sendmail RFC 5322 validation

Mock accepts any stdin. Real `sendmail -t` validates RFC 5322 headers:
valid `To:` required, proper header/body blank-line separation, header
format. If `compose_confirmation()` or `compose_error()` produce
malformed output, tests pass but confirmation e-mails bounce on real
Postfix.

**Verdict (from walkthrough):** RESOLVED. Both compose functions use
`\r\n` line endings, have proper header/body blank-line separation
(`\r\n\r\n`), and include valid `To:`, `From:`, `Subject:` headers.
Real sendmail should accept these.

### 2. chown with nonexistent group

Mock chown only checks file existence. Real chown validates
`owner:group` against system user/group databases. The code calls
`adduser --system --group` which creates both user and group, and
`run_cmd()` checks exit codes — so adduser failure propagates. But
there is no explicit post-adduser verification (e.g., `getent group`).

**Verdict (from walkthrough):** Low risk in practice. `adduser
--system --group` atomically creates both user and group on Debian.
If it exits 0, both exist. If it fails, `run_cmd()` propagates the
error and postinst aborts before reaching chown.

## MEDIUM Risk — Worth verifying

### 3. systemd unit file validity

Mock systemctl always succeeds. Real `systemctl daemon-reload`
validates the .service file. A syntax error in the unit file would
cause daemon-reload to fail and the daemon would never start, but
tests would show success.

**Verdict (from walkthrough):** The .service file is syntactically
correct and uses standard directives. However, its sandboxing
interacts badly with the PID file path — see Part 2, finding #1.

### 4. postalias format rejection

Mock creates `.db` without validating alias file syntax. Real
postalias is strict about alias format (colon-separated, proper line
endings, continuation lines). The alias-file crate's `serialize()` is
tested independently.

**Verdict (from walkthrough):** RESOLVED. The serialize format is
standard Postfix alias syntax: `name: destination\n` with `#` comment
lines for metadata, separated by blank lines. Real postalias should
accept this without issue.

### 5. postconf output parsing

Real Postfix may return `alias_maps` with multiple comma-separated
entries, varied path formats, or map types beyond what tests exercise.
Code splits on comma and checks type prefixes — probably correct.

**Verdict (from walkthrough):** RESOLVED. The parsing in
`check_alias_in_maps()` handles multiple entries, strips whitespace,
recognizes 7 file-based map types, and skips unknown types gracefully.
Robust against real-world postconf output.

## LOW Risk — Noted but not actionable

- postmap mock error message says "postalias" — cosmetic mock bug
  only, real postmap prints correctly
- adduser mock uses fixed UID 999 — real adduser allocates
  dynamically, code never depends on specific UID
- Mock doesn't create /etc/group entries — real `adduser --group` does
- deluser/delgroup use `run_cmd_allow_failure` — tolerant by design
- chmod mock delegates to real /bin/chmod — no fidelity gap
- `which` command not mocked — only used in advisory guidance section

## Mock improvements worth making (optional, for test quality)

These don't affect first-run correctness but would make tests more
realistic:

- chown mock: validate owner:group against mock passwd file
- adduser mock: also write to a mock group file
- systemctl mock: check unit file exists before accepting
  enable/start

---

# Part 2: Dry-Run Walkthrough Findings

End-to-end trace of the two critical paths through the actual code,
noting every external interaction and assumption.

## Path 1: Installation (`dpkg -i` → postinst → setup → daemon start)

### BUG: PID file path incompatible with systemd sandboxing

**Severity: CRITICAL — guaranteed first-run failure**

The daemon will fail to start every time under the systemd service
configuration.

Details:

- `constants.rs:29` defines `SERVER_PID_PATH` as
  `/var/run/alias_sync.pid`
- The service file specifies `ProtectSystem=strict` which makes the
  root filesystem (including `/var/run/`) read-only
- `RuntimeDirectory=alias_sync` creates a *writable directory* at
  `/var/run/alias_sync/` — but the code writes to
  `/var/run/alias_sync.pid` (in the read-only parent)
- `ReadWritePaths` only lists `/var/lib/alias_sync`

The daemon will crash on startup with a permission error writing the
PID file. systemd will restart it (Restart=on-failure, RestartSec=5),
and it will crash again. Indefinitely.

Fix options:

1. Change PID path to `/var/run/alias_sync/alias_sync.pid` to use
   the RuntimeDirectory that systemd already creates and makes
   writable. Requires updating constants.rs and the validation in
   runtime_config.rs.
2. Drop the PID file entirely. For `Type=simple` services, systemd
   tracks the main PID automatically. The PID file is only used for
   writing at startup and deleting at shutdown — nothing reads it.
3. Add `ReadWritePaths=/var/run` to the service file. Works but
   weakens sandboxing unnecessarily.

### Private key briefly world-readable during install

**Severity: LOW**

During setup (installation.rs), `server.key` is created with the
process umask (likely 644 as root), then later chmod'd to 600 in the
ownership-fixing phase. There is a brief window where the private key
is world-readable.

On a single-user Raspberry Pi this is negligible. On a shared system
it could matter. The fix would be to create the file with restricted
permissions from the start (e.g., using `fs::set_permissions` or
opening with explicit mode before writing).

### postinst interactive prompts don't check is_terminal()

**Severity: LOW-MEDIUM**

The Postfix guidance prompt and final instructions prompt in
`postinst_configure_first_install()` call `stdin().read_line()`
without checking `is_terminal()`. The `run_setup()` function does
check, but postinst's own prompts do not.

Behavior with non-interactive stdin:
- `< /dev/null`: reads EOF, `read_line` returns Ok(0), prompts are
  silently skipped (probably fine)
- Piped stdin with no data and no EOF: hangs indefinitely
- Automated deployment tools (Ansible, CI): may hang

This is not a first-run risk for manual `dpkg -i` installation, but
would block automated deployments.

### No verification that daemon actually started

**Severity: LOW-MEDIUM**

`systemctl start alias_sync.service` returns immediately for
`Type=simple` services. If the daemon crashes on startup (e.g., the
PID file bug above), postinst completes successfully and reports no
error. The user sees "installation complete" but the daemon is in a
crash loop.

The postinst could call `systemctl is-active alias_sync.service`
after a brief sleep to verify, but this is unusual for Debian
packages and may not be worth adding.

## Path 2: E-mail pipe → sync → confirmation

### E-mail format: verified correct

Both `compose_confirmation()` and `compose_error()` produce valid
RFC 5322 messages:
- `\r\n` line endings throughout
- Proper blank line (`\r\n\r\n`) between headers and body
- Valid `To:`, `From:`, `Subject:` headers
- No unescaped special characters in header values (alias names are
  validated to alphanumeric/underscore/hyphen/period only)

Real `sendmail -t` should accept these without issue.

### Alias file format: verified correct

The `serialize()` output follows standard Postfix alias syntax:
```
# 2026-02-13 — description text
alias_name: destination

```

Real postalias should process this correctly. The em-dash in metadata
comments is in a `#` comment line, which postalias ignores entirely.

### Wire format: both sides use identical code

Since both servers run the same binary, the WireMessage JSON format
(serde `#[serde(tag = "type")]`) is guaranteed to be compatible. No
version negotiation needed for v1.

### Initial state must match on both servers

If both servers run `setup` independently, both create an empty alias
file (`""`). The BLAKE3 fingerprint of an empty string is
deterministic, so the first sync will find matching fingerprints.

Risk: if someone manually edits one server's alias file before the
first sync (even adding a trailing newline), fingerprints will
mismatch and the first alias creation will fail with a mismatch error.
The user can retry and it will work on the second attempt (the
responder will have updated its file). This is by design, not a bug.

### Sendmail failure is non-fatal

If `sendmail -t` fails (misconfigured Postfix, sendmail not in PATH),
the confirmation e-mail is not sent but the alias was already created
successfully on both servers. The error is logged via syslog. The user
won't get a confirmation but the alias works. Acceptable degradation.

### Postalias failure after peer commit

If postalias fails after the peer has already committed, the alias
files diverge: peer has the new alias in its .db, local has the text
file updated but no .db. The code attempts rollback of the text file
but the peer's commit is not rolled back. This is a known edge case
documented in the spec. Recovery: run `postalias` manually.

---

# Summary: Action Items

1. **FIX (critical):** PID file path — either move to
   `/var/run/alias_sync/alias_sync.pid` or drop it entirely
2. **Consider:** Tightening server.key file creation permissions
3. **Consider:** Adding is_terminal() check to postinst prompts
4. **No action needed:** E-mail format, alias format, wire format,
   postconf parsing — all verified correct
