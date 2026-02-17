# Plan: `configure-postfix` Subcommand

## Context

Version 1.0.2 broke all mail delivery on production install. The
installer set `transport_maps = hash:/etc/postfix/transport` via
postconf, but never created the transport file -- it printed
placeholder instructions for the admin to do it manually. When
`postmap` failed silently (`run_cmd_allow_failure`) and `postfix
reload` ran, Postfix couldn't open the transport table and deferred
all mail. See `docs/development/postmortem-transport-maps.md`.

The fix: the program creates the transport file itself (it can query
`mydestination` for the domains), handles all postconf changes, and
never reloads Postfix unless everything succeeded.

## New CLI Subcommand

`alias_sync configure-postfix` -- shows a report of what would
change, then asks "Apply? [y/N]". Non-interactive mode shows the
report and exits.

Handled before `Config::load()` in main.rs (like `Setup`), since
it only needs postconf and base_path.

## Files to Create

### `src/modules/configure_postfix.rs`

New module with all the logic:

**Pure functions (no I/O, easy to test):**

- `filter_domains(mydestination: &str, myhostname: &str) -> Vec<String>`
  Split on `,`, trim, exclude: empty, `localhost`, starts with `$`,
  no dot (bare hostnames), exact match of myhostname. Deduplicate.

- `generate_transport_block(domains: &[String]) -> String`
  Produces marked block:
  ```
  # >>> alias_sync managed entries - do not edit <<<
  makeaddress@borg.org    alias_handler:
  makeaddress@other.org    alias_handler:
  # <<< alias_sync managed entries >>>
  ```
  Uses `MAKEALIAS_ADDRESS` constant.

- `needs_entry(current_value: &str, our_entry: &str) -> bool`
  Checks whether a comma-separated postconf value already contains
  our entry.

- `add_entry(current_value: &str, our_entry: &str) -> String`
  Appends our entry to the comma-separated value.

- `remove_entry(current_value: &str, our_entry: &str) -> String`
  Removes our entry from the comma-separated value.

- `remove_marked_block(file_contents: &str) -> String`
  Strips everything between (inclusive) the marker comments.

**Report building (queries postconf, no mutations):**

- `build_report(base_path: &Path) -> Result<PostfixConfigReport>`
  Queries: `mydestination`, `myhostname`, `alias_maps`,
  `alias_database`, `transport_maps`. Checks current state.
  Returns struct describing all needed changes.

- `print_report(report: &PostfixConfigReport)`
  Formats report to stderr.

- `PostfixConfigReport` struct with fields for each change action
  and a `nothing_to_do()` method.

**Apply (mutations, strict error handling):**

- `apply_postfix_config(report: &PostfixConfigReport, base_path: &Path) -> Result<()>`
  1. Write transport file (with markers)
  2. Run `postmap` -- bail on failure (NOT `run_cmd_allow_failure`)
  3. Verify `.db` exists
  4. Run `postconf alias_maps = ...` if needed
  5. Run `postconf alias_database = ...` if needed
  6. Run `postconf transport_maps = ...` if needed
  7. Run `postfix reload` -- only if all above succeeded

**Purge:**

- `remove_postfix_config(base_path: &Path) -> Result<()>`
  Remove our transport entries (by markers), clean postconf values,
  reload. Best-effort (log errors, don't fail purge).

**Entry point:**

- `run_configure_postfix(base_path: &Path) -> Result<()>`
  Build report, print it, prompt "Apply? [y/N]" if interactive.

### `src/modules/configure_postfix_tests.rs`

Unit tests for pure functions, integration tests using mock
commands. See test plan below.

## Files to Modify

### `src/modules/constants.rs`
- Add `pub const TRANSPORT_FILE_PATH: &str = "/etc/postfix/transport";`

### `src/modules/cli.rs`
- Add `ConfigurePostfix` variant to `Command` enum

### `src/modules/mod.rs`
- Add `pub mod configure_postfix;`

### `src/main.rs`
- Handle `ConfigurePostfix` before `Config::load()`, same pattern
  as `Setup`:
  ```rust
  if let Command::ConfigurePostfix = cli.command {
      return configure_postfix::run_configure_postfix(&cli.base_path);
  }
  ```

### `src/modules/installation.rs`
- Replace `postfix_install_guidance(base_path)?;` call (line 344)
  with a report-only call that prints the configure-postfix report
  and tells admin to run `sudo alias_sync configure-postfix`
- Replace `postfix_purge_guidance(base_path)` call with
  `configure_postfix::remove_postfix_config(base_path)`
  (best-effort, log errors)
- Remove dead functions: `postfix_install_guidance`,
  `postfix_purge_guidance`, `check_makealias_conflict`,
  `strip_table_type`
- Incorporate the `MAKEALIAS_ADDRESS` conflict check into the new
  report as a warning

### `src/bin/mock_commands.rs`
- Extend `mock_postconf` to handle write mode (args containing `=`
  without `-h`): update `mock_postconf.toml` so subsequent queries
  see the new value
- Add defaults for `mydestination` and `myhostname`:
  ```rust
  "mydestination" => "mail.example.com, example.com, localhost",
  "myhostname" => "mail.example.com",
  ```

## Existing Code to Reuse

- `postfix::query_postconf()` -- query postconf values
  (`src/modules/postfix.rs:103`)
- `postfix::run_postmap()` -- run postmap with error checking
  (`src/modules/postfix.rs:47`)
- `postfix::reload_postfix()` -- reload postfix
  (`src/modules/postfix.rs:52`)
- `installation::run_cmd()` -- run command with error check
  (`src/modules/installation.rs:23`)
- `installation::run_cmd_stdout()` -- run and capture output
  (`src/modules/installation.rs:54`)
- `runtime_config::resolve_path()` -- base_path-aware path
  resolution (`src/modules/runtime_config.rs:16`)
- `MAKEALIAS_ADDRESS`, `ALIAS_FILE_PATH`, `PKG_NAME` from constants

## Test Plan

**Unit tests (pure logic):**
1. `filter_domains` -- basic, excludes myhostname, excludes bare
   hostnames, excludes `$` variables, deduplicates, empty input
2. `generate_transport_block` -- correct format with markers
3. `needs_entry` / `add_entry` -- already present, not present,
   empty current value
4. `remove_marked_block` -- removes block, preserves other entries,
   no-op when no markers

**Integration tests (mock commands):**
5. `build_report` with mock postconf returning realistic values
6. Apply creates transport file with correct content and `.db`
7. Apply on existing transport file replaces marked block,
   preserves other entries
8. Postmap failure prevents reload (check mock log)
9. `nothing_to_do` when already configured

## Implementation Order

1. Constants (`TRANSPORT_FILE_PATH`)
2. Pure functions + unit tests in `configure_postfix.rs`
3. Report struct, `build_report`, `print_report`
4. `apply_postfix_config` with strict error handling
5. `remove_postfix_config` for purge
6. Mock postconf extensions (write mode, mydestination/myhostname)
7. CLI wiring (cli.rs, mod.rs, main.rs)
8. Installation.rs migration (replace guidance functions)
9. Integration tests
10. `just ci` to verify

## Implementation Notes

- Use Sonnet or Haiku subagents for straightforward subtasks
  (e.g., writing boilerplate, running tests) to save cost and time.
  Reserve Opus for design decisions and tricky logic.

## Verification

- `just test` -- all existing + new tests pass
- `just lint` -- no warnings
- `just ci` -- full CI pipeline
- Manual: `just setup-debug && just dev` with mock commands, run
  `alias_sync --base-path ./data/debug_filesystems/server-a configure-postfix`
  and verify the report shows correct domains and actions
