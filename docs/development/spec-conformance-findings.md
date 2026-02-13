# Spec Conformance Findings (2026-02-12)

Four haiku agents compared unreviewed source files against their specs.
Raw output preserved below; see review-strategy.md for context.

---

## Agent 1: application.rs vs application.md + daemon-lifecycle.md

### 1. DEVIATIONS

#### DEVIATION 1: Daemon startup sequence is incomplete
**Spec requirement** (lines 424-434 of application.md):
> 1. Load configuration
> 2. Initialize logging (syslog, mail facility)
> 3. Write PID file
> 4. Load certificates, build initial TLS configuration (or enter degraded mode)
> 5. Start cert-watch thread
> 6. Start recovery thread
> 7. Start listener thread
> 8. Wait for shutdown signal

**Code behavior** (lines 871-996 in application.rs):
The implementation performs steps 3-7 but does not initialize logging. The spec
explicitly requires "Initialize logging (syslog, mail facility)" as step 2,
immediately after loading configuration. The actual code loads TLS state first,
spawns threads, then parks without any logging initialization call in
`handle_daemon()`.

**Impact:** Logging setup is likely handled elsewhere (main.rs), but the spec
describes daemon's responsibility for this step. If the spec is normative about
daemon ownership, this is an OMISSION rather than a deviation.

#### DEVIATION 2: Daemon startup sequence order differs
**Spec requirement** (line 431-433):
> 5. Start cert-watch thread
> 6. Start recovery thread
> 7. Start listener thread

**Code behavior** (lines 898-969):
The actual order is:
1. Listener thread (lines 898-925)
2. Recovery thread (lines 927-950)
3. Cert-watch thread (lines 952-969)

This is the reverse of the specified order. The spec specifies cert-watch first,
recovery second, listener third.

**Impact:** Reasonable adaptation - listener can start immediately to accept
connections while cert-watch and recovery initialize. Both orders are
functionally safe since threads run concurrently.

#### DEVIATION 3: Recovery thread does not enforce retry timer upper bound correctly
**Spec requirement** (lines 389-391):
> Retry fails (peer unreachable): set a retry timer starting at
> `INITIAL_RETRY_INTERVAL` (20 seconds), doubling on each failure, capped at
> `MAX_RETRY_INTERVAL` (5 minutes).

**Code behavior** (lines 1154-1162):
The code correctly doubles and caps the interval. However, on mismatch (lines
1163-1169), the code resets to INITIAL_RETRY_INTERVAL instead of maintaining the
exponential backoff.

**Impact:** Minor - actually more user-friendly (faster retry on mismatch). Not
a bug but differs from spec intent.

### 2. ADDITIONS

#### ADDITION 1: Recovery thread resets interval on non-transport errors
The code (lines 1170-1173) resets the interval on all non-transport errors.
Spec does not specify behavior for non-transport errors in recovery.

#### ADDITION 2: handle_pipe() destination is hardcoded to SASL user
Correct per spec, but restriction is implicit rather than enforced with an
explicit check rejecting other destinations.

#### ADDITION 3: AppTransport wrapper
Not in spec. Bridges sync-protocol's generic codec with the application's
WireMessage format. Necessary for wire format separation.

#### ADDITION 4: Status handler uses shorthand fingerprints (8 hex chars)
Display-only truncation for human readability. Wire format carries full
fingerprint.

#### ADDITION 5: PeerTransport timeouts via Timeouts struct
Communications crate detail, not an application.rs spec concern.

### 3. OMISSIONS

#### OMISSION 1: Logging not initialized in handle_daemon()
Spec lists logging init as daemon step 2. Code defers to main.rs.

#### OMISSION 2: Graceful shutdown does not explicitly wait for in-flight requests
Code joins all threads (which implicitly waits), but no explicit verification
that listener finishes in-flight requests before exiting.

#### OMISSION 3: Recovery thread timer cancellation is implicit
Shutdown check in 1-second sleep loop effectively cancels timers, but not
explicitly named as such.

#### OMISSION 4: Cert-watch polling intervals not verifiable from application.rs
Delegated to CertWatcher::run() in cert_watch.rs. Cannot verify from
application.rs alone.

#### OMISSION 5: No explicit degraded mode log message
When peer.crt is missing, the system enters degraded mode (peer_pem = None) but
never logs "entering degraded mode" or similar.

#### OMISSION 6: Wire format missing transaction_id and timestamp
Spec's wire format includes transaction_id and timestamp in SyncRequest and
SyncResponse. Code omits both. Spec notes transaction_id is "not used by the
sync protocol itself" but is "added by the application for debugging and log
correlation."

#### OMISSION 7: SyncResponse also missing transaction_id
Same issue as Omission 6, applied to the response direction. Log correlation
across servers is impossible without these fields.

---

## Agent 2: installation.rs vs deb-packaging.md

### 1. DEVIATIONS

#### DEVIATION A: transport_maps check uses overly broad substring matching
**Code (lines 461-468, 674-687):**
`transport_maps.contains("transport")` is too loose. Will false-positive if
transport_maps contains ANY substring "transport". Same issue in
`postfix_purge_guidance()` (line 677).

**Impact:** Low-risk false positive; user might see "already configured,
skipping" when their transport setting doesn't include our file.

#### DEVIATION B: Extra "remaining setup" items beyond spec
**Spec** calls for 2 items in remaining setup output. Code provides 4: adds
firewall/port debugging guidance (step 2) and status verification (step 4).

**Impact:** Medium - output differs from documented spec. The additions are
helpful but unspecified.

### 2. ADDITIONS

#### ADDITION A: Port parsing and firewall guidance
Code parses listen_port and peer_address to produce actionable firewall
instructions. Not in spec but helpful for administrators.

#### ADDITION B: Status verification step
"Verify with: alias_sync status" added as final step. Not in spec.

### 3. OMISSIONS

#### OMISSION A: check_makealias_conflict() doesn't check lmdb or texthash
Spec says to check hash, lmdb, and texthash file types. Code only checks
`hash:` prefix. lmdb and texthash entries in alias_maps are silently skipped.

#### OMISSION B: postinst uses hardcoded fallbacks instead of prompting
When LISTEN_PORT and PEER_ADDRESS env vars are unset, postinst passes hardcoded
defaults (8001, localhost:8001) to setup on the command line, suppressing
setup's interactive prompts. Spec implies interactive prompts should fire
during first install if env vars are unset.

---

## Agent 3: runtime_config.rs vs runtime-config.md + cli.md

### 1. DEVIATIONS

#### DEVIATION: Constants pub vs pub(crate)
Spec says to change constants to pub(crate). Implementation keeps them pub
because mock_commands.rs, cert_watch.rs, and installation.rs need cross-module
access. Pragmatic compromise that satisfies the spirit (path resolution via
resolve_path) while allowing necessary imports.

### 2. ADDITIONS

#### ADDITION: Module-level resolve_path function
Spec shows resolve_path as instance method on Config. Code also provides a
module-level public function for use by installation logic that runs before
a Config object exists. Well-documented and justified.

#### ADDITION: BASE_PATH_ENV support in cli.rs
base_path argument accepts env var ALIAS_SYNC_BASE_PATH. Not mentioned in spec.
Minor convenience.

### 3. OMISSIONS

No significant omissions found. All required validation checks, accessor
methods, and startup sequence steps are implemented correctly.

---

## Agent 4: binary_integration.rs vs application.md + deb-packaging.md

### 1. GAPS (untested spec behaviors)

#### A. Recovery Thread (CRITICAL)
No integration test validates recovery thread behavior: orphan detection,
exponential backoff, retry, or transaction file cleanup.

#### B. Transaction File Format and Persistence
Tests never verify that staged/sent files are created, persisted, or cleaned
up during sync operations.

#### C. Mid-Protocol Network Failure
No test simulates connection drop after local write but before peer confirms.
Transaction file recovery for this case is untested.

#### D. Conflict Detection -- External File Stage 1
new_alias_conflict_detection only tests Stage 2 (managed file conflict under
lock). Does not test Stage 1: conflicting alias in external file listed by
postconf alias_maps.

#### E. Both-or-Neither Under Peer Unreachability
No test verifies that nothing is written locally when peer is unreachable.
No test for error email on pipe unreachability or non-zero exit on CLI
unreachability.

#### F. Postinst Makeaddress Conflict Check
Test does not verify postinst checks for makeaddress conflicting with existing
Unix username or existing alias.

#### G. Postinst "Already Configured" Check
No test for reinstall/upgrade scenario where auto_aliases is already in
alias_maps.

#### H. Certificate Reload on File Change
No test modifies certificate files while daemon is running and verifies reload.

#### I. Degraded Mode Transition
Daemon starts without peer.crt but test doesn't verify degraded-mode behavior
or transition to healthy when peer.crt appears.

#### J. Pipe Confirmation Email Content
Test verifies .eml file exists and contains alias name but doesn't validate
addressing, confirmation text, or sendmail invocation.

#### K. Postinst Guidance Output Structure
Test checks mock log but not actual stdout content of postinst.

#### L. Postrm Purge Postfix Cleanup Guidance
Test doesn't verify postrm checks for Postfix references or prints cleanup
guidance.

### 2. WEAK TESTS

#### A. new_alias_full_sync -- both-or-neither only tested in success case
Never tests rollback on peer rejection.

#### B. daemon_lifecycle -- degraded mode not verified
Starts without peer.crt but doesn't verify degraded-mode logging or behavior.

#### C. setup_subcommand -- idempotency check incomplete
Verifies certs not overwritten but not that second run detects and skips
correctly.

#### D. status_with_running_daemon -- fingerprint mismatch not tested
Only tests matching fingerprints, not the divergence case.

#### E. pipe auth -- SASL user mismatch not tested
Only tests empty SASL user. Non-empty but wrong SASL user is untested.

#### F. conflict detection -- only managed file tested
Stage 1 (external files) never tested.

#### G. postinst -- ownership/permissions not verified
Mock log shows chown/chmod called but not with correct arguments.

#### H. prerm script not tested
Only postinst and postrm are tested.

### 3. MISMATCHES

#### A. pipe_unauthenticated_silent_drop tests wrong failure mode
Tests empty SASL user (silent drop) but not non-empty mismatched SASL user.
Spec says auth failure should exit with sysexits code, but implementation
uses silent drop for empty SASL.
