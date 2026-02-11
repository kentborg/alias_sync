# Plan: Implement mock_commands Binary (Step 5)

## Context

Phase 1 (library crates) is done. Phase 2 step 5 is the mock_commands binary — needed
before the .deb can be tested. The stub at `src/bin/mock_commands.rs` dispatches on
argv[0] but prints "not yet implemented" for all 11 commands. We need to implement them
all, add the `just setup-mocks` recipe, and create the debug filesystem plumbing.

## Files to modify

1. **`src/bin/mock_commands.rs`** — replace stub with full implementation (~400 lines)
2. **`src/modules/constants.rs`** — change 3 constants from `pub(crate)` to `pub`
3. **`Justfile`** — add `setup-mocks` recipe
4. **`docs/implementation-order.md`** — mark step 5 DONE

## Design decisions

- **No `[[bin]]` changes** — auto-discovery already finds both bin targets
- **No chrono dependency** — use `std::time::SystemTime` for epoch-based timestamps
- **Single file** — all 11 handlers + dispatch + logging in one file (~400 lines)
- **`main()` returns `ExitCode`** — handlers return `Result<ExitCode>` so getent (exit 2)
  and systemctl is-active (exit 3) can express their specific exit codes
- **On-demand directory creation** — sendmail and logging create dirs if missing;
  etc/passwd must already exist (created by `just setup-mocks`)
- **Obey all workspace clippy lints** — no `#[allow(...)]` needed

## Constants visibility (constants.rs)

Change from `pub(crate)` to `pub`:
- `PKG_NAME` — adduser/deluser need the service username
- `VAR_LIB_DIR` — sendmail mock_mail spool path
- `BASE_PATH_ENV` — every mock reads this env var

## mock_commands.rs structure

```
main() -> ExitCode
  extract command name from argv[0]
  "mock_commands" or unknown-as-self → print usage, exit 0
  read BASE_PATH_ENV → base_path
  collect remaining args
  log_invocation(base_path, name, args)
  dispatch to handler → Result<ExitCode>

log_invocation() — append "[epoch_secs] name arg1 arg2..." to {base}/var/log/mock_commands.log

11 handler functions, each taking (&Path, &[String]) -> Result<ExitCode>:
  sendmail    — read stdin, write to {base}/var/lib/alias_sync/mock_mail/{epoch}_{pid}.eml
  postconf    — return canned values; read mock_postconf.toml if present
  postalias   — verify file exists, touch {path}.db
  postmap     — same as postalias (shared helper)
  postfix     — print reload message
  adduser     — validate --system, append to {base}/etc/passwd, print matching output
  getent      — search {base}/etc/passwd, exit 2 if not found
  chown       — validate path exists, silent
  chmod       — delegate to /bin/chmod (avoid recursion)
  systemctl   — recognize actions; enable prints symlink msg; is-active exits 3
  deluser     — validate --system, remove from {base}/etc/passwd
```

## Justfile setup-mocks recipe

Depends on `build`. For both server-a and server-b:
- Creates `usr/sbin/`, `usr/bin/`, `var/log/`, `etc/postfix/`, `var/lib/alias_sync/mock_mail/`
- Touches `etc/passwd`
- Creates symlinks: `usr/sbin/{sendmail,postalias,postconf,postmap,postfix,adduser,deluser,systemctl}` and `usr/bin/{getent,chown,chmod}` all pointing to absolute `$(pwd)/target/debug/mock_commands`

## Verification

1. `just fmt && just lint && just test` — no regressions
2. `just build && just setup-mocks` — symlinks created
3. Smoke test: `ALIAS_SYNC_BASE_PATH=./data/debug_filesystems/server-a ./data/debug_filesystems/server-a/usr/sbin/postconf -h alias_maps` should print `hash:/etc/aliases`
4. Smoke test: `echo "test" | ALIAS_SYNC_BASE_PATH=./data/debug_filesystems/server-a ./data/debug_filesystems/server-a/usr/sbin/sendmail -t` should create an .eml file and a log entry
