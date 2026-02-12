# Phase 2 Step 6: .deb Packaging

## Context

This is the next step in the implementation order. The three library
crates, the CLI/constants/runtime_config modules, and mock_commands
are all done (161 tests passing). Now we implement the setup
subcommand, installation logic, maintainer_scripts binary, and
cargo-deb configuration so we can build a .deb and exercise the full
install/upgrade/purge lifecycle with `dpkg --root` and mock commands.

The spec is `specs/deb-packaging.md`. The user's goal: build a .deb
that works correctly the first time.

## Scope

1. **setup subcommand** — create dirs, config, certs, alias file, postalias
2. **installation.rs** — postinst/prerm/postrm logic in Rust
3. **maintainer_scripts.rs** — dispatch binary with DPKG_ROOT handling
4. **Cargo.toml** — rcgen dependency, `[package.metadata.deb]` section
5. **Justfile** — build-deb recipe, setup-debug recipe
6. **mock_commands.rs** — add delgroup mock, add transport file to setup
7. **Tests** — unit tests for setup/cert gen, command helpers

## Files to Modify

| File | Change |
|------|--------|
| `src/modules/constants.rs` | 6 constants from `pub(crate)` to `pub` |
| `src/modules/runtime_config.rs` | Extract public `resolve_path()` free function |
| `src/modules/installation.rs` | Full implementation (~400-500 lines) |
| `src/main.rs` | Wire setup subcommand, add PATH prepending |
| `src/bin/maintainer_scripts.rs` | Full rewrite (~120-150 lines) |
| `src/bin/mock_commands.rs` | Add delgroup, add transport file to setup |
| `Cargo.toml` | Add rcgen + time deps, `[package.metadata.deb]` |
| `Justfile` | Replace `deb` with `build-deb`, add `setup-debug` |
| `packaging/scripts/.gitignore` | New: ignore build artifacts, keep README |

## Implementation Steps

### Step 1: Infrastructure (constants visibility + resolve_path)

**constants.rs**: Change from `pub(crate)` to `pub`:
- `CONFIG_DIR`, `ALIAS_FILE_PATH`, `SERVER_KEY`, `SERVER_CERT`,
  `PEER_CERT`, `MAKEALIAS_ADDRESS`

**runtime_config.rs**: Extract the private `resolve_path_static` method
to a public module-level function:
```rust
pub fn resolve_path(base_path: &Path, path: &str) -> PathBuf {
    let stripped = path.strip_prefix('/').unwrap_or(path);
    base_path.join(stripped)
}
```
Have `Config` methods delegate to it.

Pure refactor, existing tests pass unchanged.

### Step 2: setup subcommand + cert generation

**Cargo.toml**: Add `rcgen = "0.13"` and `time = "0.3"` to
`[dependencies]`.

**installation.rs** — add `run_setup()`:
1. Resolve config_dir and var_lib_dir via `resolve_path()`
2. `fs::create_dir_all` for both (idempotent)
3. If `config.toml` missing: get values from args, or prompt if
   stdin is terminal (`std::io::IsTerminal`), or error if
   non-interactive with missing args. Write TOML.
4. If `server.key` missing: generate EC P-256 self-signed cert
   with rcgen (CN = `alias-sync-{hostname}`, 10-year validity).
   Write PEM files.
5. If `auto_aliases` missing: create empty file
6. Run `postalias` on alias file via `std::process::Command`

**main.rs**: Replace setup stub with call to `run_setup()`. Add
PATH prepending (`{base_path}/usr/sbin:{base_path}/usr/bin`) early
in startup, before subcommand dispatch.

Cert generation helper using rcgen 0.13:
```rust
fn generate_self_signed_cert(cn: &str) -> Result<(String, String)>
```
Uses `rcgen::KeyPair::generate()` (EC P-256 default),
`CertificateParams` with DN CN and 10-year validity via
`time::OffsetDateTime`, returns (key_pem, cert_pem).

### Step 3: Command helpers + postinst

**installation.rs** — add helpers:
- `run_cmd(program, args)` — run, log, check success
- `run_cmd_allow_failure(program, args)` — return bool
- `run_cmd_stdout(program, args)` — capture output

**postinst_configure_first_install(base_path)**:
1. Check user: `getent passwd PKG_NAME`. If exit 2, run
   `adduser --system --group --no-create-home --home /nonexistent PKG_NAME`
2. Run `alias_sync setup` with `--base-path`, `--listen-port`
   (from `LISTEN_PORT` env, default 8001), `--peer-address`
   (from `PEER_ADDRESS` env, default "localhost:8001")
3. Fix ownership per spec table (chown/chmod calls)
4. Postfix guidance: query `postconf -h`, print current vs
   suggested values, check MAKEALIAS_ADDRESS conflict, prompt
   Enter/s. On Enter: run `postmap` + `postfix reload`. On s:
   print skip reminder.
5. `systemctl daemon-reload`, `enable`, `start`
6. Print remaining steps (cert exchange, group membership)

**postinst_configure_upgrade(base_path)**: daemon-reload + restart

### Step 4: prerm + postrm_purge

**prerm(base_path)**:
- `systemctl stop PKG_NAME` (allow failure)
- `systemctl disable PKG_NAME` (allow failure)

**postrm_purge(base_path)**:
1. Delete config files (config.toml, server.key, server.crt,
   peer.crt) from CONFIG_DIR; rmdir if empty
2. Delete data files (auto_aliases, auto_aliases.db, staged.*,
   sent.*) from VAR_LIB_DIR; rmdir if empty
3. `deluser --quiet --system PKG_NAME` (allow failure)
4. `delgroup --quiet --system PKG_NAME` (allow failure)
5. Postfix cleanup guidance (skip if postconf not found)

### Step 5: maintainer_scripts binary

Rewrite `src/bin/maintainer_scripts.rs`:
- `main()` returns `ExitCode` (catch errors, eprintln)
- Read DPKG_ROOT from env; derive base_path (default `/`)
- If DPKG_ROOT set: prepend `{base_path}/usr/sbin` and
  `{base_path}/usr/bin` to PATH; export `ALIAS_SYNC_BASE_PATH`
- Dispatch on argv[0]:
  - **postinst**: parse `configure [old-version]`.
    No old-version -> first_install. With old-version -> upgrade.
  - **prerm**: call `prerm()` for all actions
  - **postrm**: `purge` -> `postrm_purge()`. Others -> no-op.

Uses `eprintln!` for messages (not syslog — runs during dpkg).

### Step 6: Add delgroup mock + transport file

**mock_commands.rs**:
- Add `mock_delgroup()` handler (silent success, like real delgroup)
- Add `"delgroup"` to SBIN_COMMANDS and dispatch
- In setup subcommand: create `etc/postfix/transport` dummy file
  in both debug filesystem trees

### Step 7: Cargo.toml deb metadata + Justfile

**Cargo.toml** — add:
```toml
[package.metadata.deb]
name = "alias-sync"
section = "mail"
priority = "optional"
depends = "postfix"
extended-description = """\
Maintainer scripts (postinst, prerm, postrm) are compiled Rust \
binaries, not shell scripts. Source code and documentation are \
included in /usr/share/doc/alias-sync/."""
maintainer-scripts = "packaging/scripts/"
assets = [
    ["target/release/alias_sync", "usr/sbin/", "755"],
    ["packaging/alias_sync.service", "lib/systemd/system/", "644"],
    ["packaging/README.maintainer-scripts", "usr/share/doc/alias-sync/", "644"],
    ["src/bin/maintainer_scripts.rs", "usr/share/doc/alias-sync/source/", "644"],
    ["src/modules/installation.rs", "usr/share/doc/alias-sync/source/", "644"],
]
```

**Justfile** — replace `deb` with:
```just
build-deb: build-release
    mkdir -p packaging/scripts
    cp target/release/maintainer_scripts packaging/scripts/postinst
    cp target/release/maintainer_scripts packaging/scripts/prerm
    cp target/release/maintainer_scripts packaging/scripts/postrm
    cargo deb --no-build
```

Add `setup-debug`, `exchange-debug-certs`, `clean-debug` recipes.

**packaging/scripts/.gitignore**: ignore `postinst`, `prerm`, `postrm`.

### Step 8: Install cargo-deb and smoke test

```bash
cargo install cargo-deb
just setup-mocks
just build-deb
```

Verify .deb exists in `target/debian/`.

## Test Strategy

**Unit tests in installation.rs**:
- `test_run_setup_creates_directories` (tempdir)
- `test_run_setup_writes_config` (verify TOML contents)
- `test_run_setup_idempotent` (run twice, no errors)
- `test_generate_cert` (verify PEM parses correctly)
- `test_run_cmd_success` / `test_run_cmd_failure` (with /bin/true, /bin/false)

**Smoke tests** (manual after build):
- `just setup-mocks && just setup-debug` — verify dirs, certs, config created
- `just build-deb` — verify .deb in target/debian/
- Inspect .deb with `dpkg --info` and `dpkg --contents`

## Verification

1. `just ci` passes (all tests, clippy, fmt, doc)
2. `just build-deb` produces a .deb
3. `dpkg --info target/debian/alias-sync_*.deb` shows correct metadata
4. `dpkg --contents target/debian/alias-sync_*.deb` shows correct file paths
5. `just setup-debug` creates dirs/config/certs/aliases under both debug trees

## Commit Plan

Likely 2-3 commits depending on natural break points:
1. Refactor (visibility + resolve_path) + setup subcommand + cert gen
2. Installation module + maintainer_scripts + delgroup mock
3. cargo-deb metadata + Justfile + build-deb smoke test

Each commit passes `just ci`.
