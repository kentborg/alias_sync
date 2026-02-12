# Code Review Strategy

## The Problem

This codebase was implemented by Claude Code sessions working from specs that
were also co-authored with Claude. A human implementer would have pushed back
on spec problems — ambiguities, contradictions, impractical requirements. Claude
instances did not. They silently resolved ambiguities, picked interpretations,
and moved on.

This means the review needs to look not just at code quality, but at the
seams between specs and implementation where problems are hiding.

## Current Status (2026-02-12)

Implementation is complete. All tests pass, CI is clean. The human has done
a quick review pass over most of the .rs files, fixing issues as found
(sessions 26-27). That pass covered:

### Reviewed (quick pass complete)

Library crates:
- crates/sync-protocol/src/ (all files)
- crates/alias-file/src/ (all files)
- crates/communications/src/ (all files)

Binary crate — leaf modules:
- src/main.rs, src/lib.rs
- src/modules/mod.rs, cli.rs, constants.rs, constants_tests.rs
- src/modules/email_format.rs, email_format_tests.rs
- src/modules/email_auth.rs, email_auth_tests.rs
- src/modules/postfix.rs, postfix_tests.rs
- src/modules/cert_watch.rs, cert_watch_tests.rs

Binary targets:
- src/bin/mock_commands.rs
- src/bin/maintainer_scripts.rs
- src/bin/inject_deb_scripts.rs

### Not Yet Reviewed (need careful attention)

These files are larger, more complex, and more dangerous — they wire
everything together, handle system state, and make correctness promises
that matter at install time:

- **src/modules/application.rs** + **application_tests.rs** — the core
  application logic: daemon, pipe handler, new-alias CLI, sync engine
  wiring, conflict detection, retry logic. This is where all the crates
  meet. Largest module.

- **src/modules/installation.rs** + **installation_tests.rs** — setup,
  postinst, prerm, postrm. Runs as root, creates users, writes config,
  generates certs, manages Postfix integration. Must work correctly on
  first run (the whole point of this project).

- **src/modules/runtime_config.rs** + **runtime_config_tests.rs** — config
  file parsing, validation, debug filesystem path resolution, BASE_PATH_ENV
  wiring. Previous session found incomplete validation here (session 8
  lesson).

- **tests/binary_integration.rs** — end-to-end tests that run compiled
  binaries as child processes. Complex fixture setup (two-server TLS,
  mock symlinks, daemon lifecycle). If these tests are wrong, they give
  false confidence.

## Review Approach for Remaining Files

These files deserve more than a quick skim. Suggested approach:

### 1. Spec Conformance Check (haiku agents, parallel)

For each unreviewed module, a haiku agent reads the corresponding spec(s)
and the source. It reports:

- **Deviations** — code does something different from spec. Likely marks
  spec problems silently resolved during implementation.
- **Additions** — code does something spec doesn't mention. Gap-filling
  by the implementing session, never approved by spec author.
- **Omissions** — spec requires something code doesn't do.

Relevant spec pairings:
- application.rs <-> specs/application.md, specs/daemon-lifecycle.md
- installation.rs <-> specs/deb-packaging.md
- runtime_config.rs <-> specs/runtime-config.md, specs/cli.md
- binary_integration.rs <-> all specs (validates end-to-end behavior)

### 2. Careful Human Review

After the spec conformance check surfaces any discrepancies, the human
reviews each file with full attention. These are the files where a bug
means a broken install 3,000 miles away, so speed is not the priority.

### 3. Code Quality (opus, sequential)

For judgment calls — error handling adequacy, edge cases, security,
test coverage gaps — use the stronger model on focused context. One
module at a time.

## What's Already Been Found and Fixed

Sessions 26-27 found and fixed during the quick review pass:
- Tightened test assertions (was hiding bugs behind is_ok() checks)
- De-personalized example strings
- Moved clippy allows to _tests.rs files where they belong
- Added chrono clock feature (was missing)
- Added expired cert tests
- Rewrote docs/installation.md as comprehensive guide
- Added verbose narration to all 9 integration tests

## What Success Looks Like

A list of concrete findings from the remaining files, resolved before
the first real run:

- Spec problems discovered via implementation deviations
- Gaps where code needs to be added or corrected
- Quality issues worth fixing before release
- Confidence that installation will work on first attempt
