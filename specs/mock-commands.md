# Mock Commands for Debug and Testing

## Overview

Testing and debugging environments need to run without a real
Postfix installation and without system-level services (systemd,
user management). Rather than skipping these interactions, we
provide mock implementations of the external commands so that the
full code path executes in both the `.deb` maintainer scripts
and the Rust program at runtime.

The mocks are implemented as a single multi-call Rust binary. It
is a separate build target, not included in the `.deb` package.
Symlinks in the debug filesystem tree give it the names of the
real commands.


## Postfix Dependencies (Runtime)

These are called by the Rust program during normal operation:

- `/usr/sbin/sendmail -t` -- deliver e-mail replies (success
  confirmations and error reports).
- `postconf -h alias_maps` -- query what alias files Postfix
  knows about, for conflict detection before creating an alias.
- `postalias <path>` -- rebuild the Postfix alias database after
  writing a new alias.

These are called during Postfix configuration guidance by the
maintainer script binary:

- `postconf -h <param>` -- query current Postfix settings to
  show current vs. suggested values.
- `postmap <path>` -- rebuild the transport map database.
- `postfix reload` -- tell Postfix to re-read its configuration.


## System Dependencies (Installation)

These are called by the maintainer script binary during
installation:

- `adduser` -- create the service user and group.
- `getent` -- check whether the service user already exists.
- `chown` -- fix file ownership to the service user.
- `chmod` -- set file permissions.
- `systemctl` -- daemon-reload, enable, start, stop, restart.
- `deluser` -- remove service user on purge.
- `delgroup` -- remove service group on purge.


## The `mock_commands` Binary

A single Rust binary built as a separate target:

```toml
# Cargo.toml
[[bin]]
name = "mock_commands"
path = "src/bin/mock_commands.rs"
```

This binary is NOT listed in the `cargo-deb` assets and is never
included in the `.deb` package. It exists only for development
and testing.

The binary dispatches on `argv[0]`:

```rust
fn main() -> Result<()> {
    let base_path = PathBuf::from(
        std::env::var(BASE_PATH_ENV)
            .context("mock commands require <BASE_PATH_ENV> to be set")?
    );

    let name = std::env::args()
        .next()
        .and_then(|a| PathBuf::from(a).file_name()
            .map(|n| n.to_string_lossy().into_owned()));

    match name.as_deref() {
        Some("sendmail") => mock_sendmail(&base_path),
        Some("postconf") => mock_postconf(&base_path),
        Some("postalias") => mock_postalias(&base_path),
        Some("postmap") => mock_postmap(&base_path),
        Some("postfix") => mock_postfix(&base_path),
        Some("adduser") => mock_adduser(&base_path),
        Some("deluser") => mock_deluser(&base_path),
        Some("delgroup") => mock_delgroup(&base_path),
        Some("getent") => mock_getent(&base_path),
        Some("chown") => mock_chown(&base_path),
        Some("chmod") => mock_chmod(&base_path),
        Some("systemctl") => mock_systemctl(&base_path),
        _ => bail!("mock_commands: unknown command: {:?}", name),
    }
}
```

When invoked directly as `mock_commands` (not via a symlink), it
prints usage information listing the supported command names.


## Debug Filesystem Layout

Symlinks in the debug tree point to the built `mock_commands`
binary:

```
./data/debug_filesystems/server-a/
├── usr/sbin/
│   ├── sendmail   -> <project>/target/debug/mock_commands
│   ├── postalias  -> <project>/target/debug/mock_commands
│   ├── postconf   -> <project>/target/debug/mock_commands
│   ├── postmap    -> <project>/target/debug/mock_commands
│   ├── postfix    -> <project>/target/debug/mock_commands
│   ├── adduser    -> <project>/target/debug/mock_commands
│   ├── deluser    -> <project>/target/debug/mock_commands
│   ├── delgroup   -> <project>/target/debug/mock_commands
│   └── systemctl  -> <project>/target/debug/mock_commands
├── usr/bin/
│   ├── getent     -> <project>/target/debug/mock_commands
│   ├── chown      -> <project>/target/debug/mock_commands
│   └── chmod      -> <project>/target/debug/mock_commands
├── etc/<PKG_NAME>/
│   └── ...
├── var/lib/<PKG_NAME>/
│   └── ...
└── var/log/
    └── mock_commands.log
```

A `just` recipe creates these symlinks after building:

- `just setup-mocks` -- creates symlinks for both server-a and
  server-b debug trees, pointing to `target/debug/mock_commands`.


## How Commands Are Found

Both the Rust program and the maintainer script binary use the
same mechanism: prepend `{base_path}/usr/sbin` and
`{base_path}/usr/bin` to PATH so that commands resolve to mocks
when running under an alternate root.

### By the Rust program (runtime)

Early in startup, after parsing `--base-path`, the program
prepends the base-path bin directories to PATH and exports
base_path for mock commands:

```rust
let prepend = format!(
    "{}/usr/sbin:{}/usr/bin",
    base_path.display(),
    base_path.display()
);
let current = std::env::var("PATH").unwrap_or_default();
std::env::set_var("PATH", format!("{}:{}", prepend, current));
std::env::set_var(BASE_PATH_ENV, &base_path);
```

After this, all `Command::new("postalias")`,
`Command::new("postconf")`, and `Command::new("sendmail")` calls
resolve through normal PATH lookup. No per-call-site logic
needed. Mock commands inherit `<BASE_PATH_ENV>` from the
environment and use it to locate their filesystem (log files,
mock passwd, mock mail spool, etc.).

In production (`--base-path /`), this prepends `/usr/sbin` and
`/usr/bin` which are already on PATH -- effectively a no-op.
The env var is set to `/`, which real commands ignore.
In debug mode, mock symlinks in the debug tree are found first.

### By the maintainer script binary (installation)

The maintainer script binary uses the same approach. On startup,
it checks for `DPKG_ROOT` in the environment. If set, it
prepends the alternate root's bin directories to PATH and
exports `<BASE_PATH_ENV>`:

```rust
if let Ok(dpkg_root) = std::env::var("DPKG_ROOT") {
    let base_path = PathBuf::from(&dpkg_root);
    let prepend = format!(
        "{}/usr/sbin:{}/usr/bin",
        base_path.display(),
        base_path.display()
    );
    let current = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{}", prepend, current));
    std::env::set_var(BASE_PATH_ENV, &base_path);
}
```

In production (`DPKG_ROOT` unset), commands run normally. Under
`DPKG_ROOT`, they resolve to the mocks and receive
`<BASE_PATH_ENV>` so they can find their filesystem root. The
same code path runs in both modes, no branches skipped.

### Non-mocked commands

Only commands with explicit symlinks in the debug tree resolve
to mocks. Everything else (e.g., `openssl` for certificate
generation) falls through to the real system PATH. If someone
accidentally creates a symlink for a command the mock binary
doesn't handle, it fails loudly ("unknown command") rather
than silently misbehaving.


## Mock Command Behaviors

### Output policy

Mock commands mimic the console output of the real commands they
replace. Real `chown` and `chmod` are silent, so mock `chown`
and `chmod` are silent. Real `adduser --system` prints
`Adding system user 'alias_sync' ...`, so mock `adduser` prints
the same. This makes debug install output look like production
install output -- you can diff them.

The detailed record of what ran lives in the log file (see
below), not in the console output.

### Logging

Every mock command logs its invocation (command name and all
arguments) to `{base_path}/var/log/mock_commands.log`. This
provides an ordered record of every external command the install
and runtime exercised, available for inspection after a test run.
This log is the testing artifact; it captures what happened
without altering the console output.


### sendmail

Invoked as: `sendmail -t` with an e-mail message on stdin.

Behavior: Read stdin to EOF. Write the message to a spool file
under `{base_path}<VAR_LIB_DIR>/mock_mail/` with a
timestamped filename. This lets tests and developers inspect
the actual e-mail the program composed. Silent on console
(like real sendmail).

Exit 0.

### postconf

Invoked as: `postconf -h <parameter_name>`

Behavior: Return canned values appropriate for a typical Postfix
installation. The mock reads a simple config file at
`{base_path}/etc/postfix/mock_postconf.toml` if it exists,
otherwise returns sensible defaults:

- `alias_maps` -> `hash:/etc/aliases`
- `alias_database` -> `hash:/etc/aliases`
- `transport_maps` -> (empty)

This allows tests to set up specific Postfix configurations
by writing the mock config before running.

Exit 0.

### postalias

Invoked as: `postalias <path>`

Behavior: Verify the path argument exists and is readable.
Create or touch a `.db` file adjacent to it (e.g.,
`auto_aliases` -> `auto_aliases.db`). This simulates what
real `postalias` does without needing the Postfix binary
database format.

Exit 0 on success, exit 1 if the input file doesn't exist.

### postmap

Invoked as: `postmap <path>`

Behavior: Same as `postalias` -- verify the file exists, touch
a `.db` file.

Note: In Postfix, `postalias` and `postmap` are distinct tools.
`postalias` builds alias databases (used for local delivery
lookups in `alias_maps`), while `postmap` builds general lookup
tables (used for `transport_maps` and other mappings). The mock
treats them identically because the mock only needs to simulate
the `.db` file creation side effect, not the actual database
format.

Exit 0 on success, exit 1 if the input file doesn't exist.

### postfix

Invoked as: `postfix reload`

Behavior: Print `postfix/postfix-script: refreshing the Postfix
mail system` (matching real postfix reload output). No other
action needed.

Exit 0.

### adduser

Invoked as: `adduser --system --group --no-create-home --home /nonexistent <username>`

Behavior: Validate that the expected flags are present (at
minimum `--system`). Append an entry to
`{base_path}/etc/passwd` so that subsequent `getent` calls
find the user. Print output matching real adduser, e.g.
`Adding system user 'alias_sync' (UID 999) ...`

Exit 0 on success.

### getent

Invoked as: `getent passwd <username>`

Behavior: Search `{base_path}/etc/passwd` for the username.
Print the matching line if found (exit 0) or exit 2 if not
found, matching real `getent` behavior.

### chown

Invoked as: `chown <owner>:<group> <path>`

Behavior: Validate the path exists. Does not change actual file
ownership (the mock user/group don't exist on the host). The
value of mock `chown` is verifying the installation module
passes the right paths and owner:group strings. Silent on
console (like real chown).

Exit 0 if the path exists, exit 1 if not (catches typos in
the installation module's file paths).

### chmod

Invoked as: `chmod <mode> <path>`

Behavior: Actually run the real `chmod` on the path. Unlike
`chown`, `chmod` works fine without special users -- the
permission bits are set for real. This validates both the
mode values and the paths.

Falls through to the real `chmod` (found via a hardcoded
`/bin/chmod` to avoid infinite recursion through PATH).

### systemctl

Invoked as: `systemctl <action> [service]`

Behavior: Recognize `daemon-reload`, `enable`, `disable`,
`start`, `stop`, `restart`, `is-active`. For `enable`, print
a symlink creation message matching real systemctl. For
`is-active`, exit 3 (inactive) since the mock service is
never running. Other actions are silent on console (matching
real systemctl behavior on success).

Exit 0 for all actions except `is-active`.

### deluser

Invoked as: `deluser --system <username>`

Behavior: Validate `--system` flag is present. Remove the
user's entry from `{base_path}/etc/passwd` if present.

Exit 0.

### delgroup

Invoked as: `delgroup --quiet --system <groupname>`

Behavior: Silent on success. Real `delgroup` is silent when the
`--quiet` flag is used. The mock does not modify the filesystem
-- the corresponding group entry was never real.

Exit 0.


## What This Tests

With mock commands in place, a debug `.deb` install under
`DPKG_ROOT` exercises:

- The maintainer scripts run every step, no branches skipped.
- `adduser` arguments are validated.
- `setup` subcommand runs for real (directories, certs, config,
  alias file).
- `postalias` is called with the right path.
- `chown`/`chmod` target the right files with the right values.
- Postfix configuration guidance runs against mock `postconf`,
  producing realistic output.
- `postmap` and `postfix reload` are called in the right order.
- `systemctl` commands are logged in sequence.

At runtime with `--base-path`:

- Alias creation calls `postconf` for conflict checking.
- Alias writes call `postalias` to rebuild the database.
- Reply e-mails are captured by mock `sendmail` for inspection.
- The full alias creation round-trip is testable on a laptop.

After a test run, `mock_commands.log` provides an ordered record
of every external interaction, which can be compared against
expectations.


## What This Does Not Test

- That real Postfix routes `makeaddress@domain` to our pipe
  transport.
- That real Postfix reads the `.db` file and resolves aliases.
- That confirmation e-mails actually arrive.
- That real `adduser` creates the user correctly on the target
  OS version.

These are verified once during the first real installation, and
by the `status` subcommand for ongoing health checks.
