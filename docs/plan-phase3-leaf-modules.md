# Phase 3 Steps 1–4: Leaf Module Implementation Plan

## Context

Phase 2 is complete: the binary crate has CLI parsing (cli.rs),
configuration loading (runtime_config.rs), installation logic
(installation.rs), mock commands (mock_commands.rs), and .deb
packaging. Five stub modules remain. This plan covers the four leaf
modules that must exist before the orchestrating application module
can be built.

Current test count: 170. All pass, lint clean.

---

## Module 1: postfix.rs (small)

**File:** `src/modules/postfix.rs`

### Purpose

Wraps Postfix command-line tools for runtime use: postalias (rebuild
.db after alias file changes), sendmail (send confirmation/error
e-mails), postconf (query settings), postfix reload, postmap.
Also implements Stage 1 conflict detection (checking external alias
files for an existing alias name).

### Public API

```rust
pub fn run_postalias(alias_file: &Path) -> Result<()>
pub fn run_postmap(file: &Path) -> Result<()>
pub fn reload_postfix() -> Result<()>
pub fn send_mail(message: &str) -> Result<()>
pub fn query_postconf(parameter: &str) -> Result<String>
pub fn alias_exists_in_external_maps(
    alias_name: &str,
    managed_file: &Path,
) -> Result<bool>
```

### Design decisions

- Uses `std::process::Command` directly. Does NOT reuse
  installation.rs helpers because: (a) those use eprintln! for
  interactive output; postfix.rs uses the `log` crate for syslog,
  and (b) the dependency direction would be wrong (postfix is
  runtime, installation is setup-time). The helpers are thin
  (~10 lines each), so no shared abstraction is needed.
- `send_mail()` pipes the message string to `sendmail -t` via
  stdin. The `-t` flag extracts recipients from headers.
- `alias_exists_in_external_maps()`: calls `postconf -h alias_maps`,
  parses the comma-separated list (e.g.
  `hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases`),
  strips type prefixes, skips the managed file, reads each
  remaining file line-by-line looking for `^alias_name:` (case-
  insensitive). Only checks file-based types (hash, lmdb,
  texthash); skips others (nis, ldap, etc.).
- All commands found via PATH (main.rs prepends base_path/usr/sbin).
- Error type: `PostfixError` enum with thiserror.

### Tests

- `run_postalias`: verify .db file created (mock creates it)
- `send_mail`: verify message captured in mock_mail/ directory
- `query_postconf`: verify returns expected parameter value
- `alias_exists_in_external_maps`: create fixture alias files
  with known entries, verify detection. Test with managed file
  excluded.
- All tests use the debug filesystem (mock_commands via PATH).

---

## Module 2: email_auth.rs (tiny)

**File:** `src/modules/email_auth.rs`

### Purpose

SASL authentication validation for the pipe subcommand. Two checks:
is the user authenticated, and does the alias destination match the
authenticated user.

### Public API

```rust
pub fn validate_pipe_auth(
    sasl_user: &str,
    destination: &str,
) -> Result<(), AuthError>

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("unauthenticated submission")]
    Unauthenticated,

    #[error("destination '{destination}' does not match user '{sasl_user}'")]
    DestinationMismatch {
        sasl_user: String,
        destination: String,
    },
}
```

### Design decisions

- Unauthenticated (empty sasl_user) -> caller exits 0 (silent
  drop, prevents backscatter). See cli.md exit codes.
- DestinationMismatch -> caller exits 77 (EX_NOPERM).
- Case-insensitive comparison (Postfix normalizes to lowercase,
  but be safe).
- new-alias subcommand does NOT call this; only pipe does.
- Pure logic, no I/O, no dependencies beyond thiserror.

### Tests

- Empty sasl_user -> Unauthenticated
- Matching user/destination -> Ok
- Mismatched user/destination -> DestinationMismatch
- Case-insensitive: "Kent" matches "kent"

---

## Module 3: email_format.rs (medium)

**File:** `src/modules/email_format.rs`

**New dependency:** `mail-parser` crate v0.11 (pure Rust, zero
external deps, 100% safe Rust, production-proven in Stalwart Mail
Server)

### Purpose

Parses incoming alias-creation e-mails (pipe subcommand reads from
stdin). Composes confirmation and error reply messages as strings.
Does NOT send them — the caller passes composed messages to
`postfix::send_mail()`.

### Public API

```rust
pub struct AliasRequest {
    pub alias_name: String,
    pub description: String,
}

pub fn parse_alias_request(
    email_bytes: &[u8],
) -> Result<AliasRequest, EmailError>

pub fn compose_confirmation(
    alias_name: &str,
    domain: &str,
    description: &str,
) -> String

pub fn compose_error(
    recipient: &str,
    domain: &str,
    error_message: &str,
    original_email: Option<&[u8]>,
) -> String

#[derive(Debug, thiserror::Error)]
pub enum EmailError {
    MissingSubject,
    EmptySubject,
    NoTextPlain,
    EmptyBody,
    MultipleLines,
    ParseError(String),
}
```

### Design decisions

- **"From " line handling**: Postfix flag=F prepends a Unix mbox
  "From " line. Must strip this before handing to mail-parser
  (it's not an RFC 5322 header). Check for leading `"From "` and
  skip to the next line.
- **Body extraction**: if text/plain, use directly. If multipart,
  walk parts looking for text/plain. CRLF->LF, strip trailing
  blank lines, enforce single non-empty line.
- **alias_name from Subject**: strip leading/trailing whitespace.
  Validation (valid alias characters) is done later by alias-file
  crate's `validate_alias_name()`, not here.
- **Confirmation e-mail**: To: `alias_name@domain` (tests the new
  alias end-to-end). From: `ADMIN_ADDRESS@domain` (postmaster).
  Subject: "New E-mail Alias Created".
- **Error e-mail**: To: recipient. From: `ADMIN_ADDRESS@domain`.
  Subject: "Error Creating E-mail Alias". Includes error details
  and truncated original.
- **Description pass-through**: body text passed to alias-file crate
  verbatim. Em-dash escaping is the alias-file crate's job.
- Composed messages are plain RFC 5322 text (no MIME needed for
  outgoing). Simple string formatting.

### Tests

- Fixture e-mails in `tests/fixtures/`: simple text/plain,
  multipart/alternative, multipart without text/plain, multi-line
  body, empty subject, trailing blank lines, "From " line present.
- Parse each fixture, verify AliasRequest or correct error variant.
- Compose confirmation, verify headers (To, From, Subject) and body.
- Compose error, verify includes error message and truncated
  original.

### Files modified

- `src/modules/email_format.rs` (rewrite from stub)
- `Cargo.toml` (add `mail-parser` dependency)
- `tests/fixtures/` (add sample .eml files)

---

## Module 4: cert_watch.rs (medium)

**File:** `src/modules/cert_watch.rs`

### Purpose

Polls certificate files (server.key, server.crt, peer.crt) for
mtime changes. Reloads TLS configuration via the communications
crate when changes detected. Implements the never-downgrade policy
and adaptive poll intervals.

### Public API

```rust
pub struct CertWatcher { .. }

impl CertWatcher {
    pub fn new(
        base_path: &Path,
        tls_state: Arc<RwLock<TlsState>>,
    ) -> Self

    /// Run the polling loop until shutdown is signaled
    pub fn run(&mut self, shutdown: &Arc<AtomicBool>)

    /// Single check cycle (public for testing)
    pub fn check_once(&mut self) -> CertCheckResult
}

#[derive(Debug)]
pub enum CertCheckResult {
    Unchanged,
    ReloadedHealthy,
    ReloadedDegraded,
    ReloadFailed(String),
}
```

### Design decisions

- **File monitoring**: `std::fs::metadata()` for mtime on all three
  cert files. Stores last-seen mtimes (Option<SystemTime> for each).
  A missing file has mtime None.
- **Reload sequence**: read files -> `CertMaterial::from_pem()` ->
  `TlsState::from_material()` -> write-lock Arc<RwLock> -> replace.
- **Never-downgrade policy**: if reload fails (e.g., key/cert
  mismatch during mid-rotation), keep previous TLS config, log
  error. Switch to degraded poll interval to catch the completion.
- **Degraded mode**: peer.crt missing but server key/cert valid.
  Functional but cannot sync. 5s poll interval.
- **Healthy mode**: all three present and valid. 30s poll interval.
- **Expiry warnings**: after successful reload, check
  `CertMaterial::server_expiry()` and `peer_expiry()`. Log warn!
  if within `CERT_EXPIRY_WARN_DAYS` (30, from communications
  crate constants or spec).
- **Shutdown responsiveness**: sleep in 1-second increments,
  checking shutdown flag between sleeps. Total sleep = current
  poll interval, but responsive to shutdown within 1s.
- **Constants used**: `CERT_POLL_INTERVAL_DEGRADED` (5s),
  `CERT_POLL_INTERVAL_HEALTHY` (30s) from constants.rs.
  Certificate file names from constants.rs (SERVER_KEY, SERVER_CERT,
  PEER_CERT). Config directory from `resolve_path(base_path,
  CONFIG_DIR)`.

### Tests

- Generate test certs with rcgen (already a dependency, used by
  installation.rs tests and communications crate tests).
- Write certs to tempdir, create CertWatcher, verify:
  - No changes -> Unchanged
  - Replace cert file -> ReloadedHealthy
  - Remove peer.crt -> ReloadedDegraded
  - Corrupt server.key -> ReloadFailed (previous config preserved)
- Verify the Arc<RwLock<TlsState>> is actually updated (read-lock
  after reload and check is_degraded() state).

---

## New Dependencies

Only one: `mail-parser` v0.11 for email_format.rs. Pure Rust, zero
external dependencies, 100% safe Rust. Consistent with the
no-OpenSSL constraint.

## Implementation Order

1. **postfix.rs** and **email_auth.rs** — independent of each other,
   can be implemented sequentially or in parallel.
2. **email_format.rs** — independent at module level (returns strings,
   doesn't call postfix), but logically follows.
3. **cert_watch.rs** — depends only on communications crate,
   independent of modules 1-3.

## Verification

After all four modules are implemented:

```bash
just ci              # fmt, lint, test, doc-check
just test-verbose    # inspect individual test output
```

Expected: test count increases from 170 to ~200-210.
All existing tests still pass (no changes to existing modules).
`just lint` clean with `--all-targets`.
