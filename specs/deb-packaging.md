# Debian Package Specification

## Overview

The program is distributed as a `.deb` package built with
`cargo-deb`. The package automates installation: binary placement,
service user/group creation, directory setup, certificate generation,
configuration, systemd integration, alias file initialization, and
guided Postfix configuration.

All installation logic is written in Rust. The dpkg maintainer
scripts (postinst, prerm, postrm) are compiled Rust binaries, not
shell scripts -- dpkg requires only that maintainer scripts are
executable. A separate small binary target (`maintainer_scripts`)
implements all three as a multi-call binary dispatching on
argv[0]. The build process copies this binary into
`packaging/scripts/` as `postinst`, `prerm`, and `postrm` before
cargo-deb packages them into the control archive.

dpkg stores maintainer scripts independently in
`/var/lib/dpkg/info/`, separate from the package's installed
files. This means even the postrm binary survives package removal
and is available during purge.

Because binary maintainer scripts are unusual, the package ships
the Rust source and a README in `/usr/share/doc/alias-sync/` so
that administrators can review what the scripts do before
installing.

The core setup logic (directories, certificates, config file,
alias file) lives in the main binary as the `setup` subcommand.
The maintainer script binary calls `alias_sync setup` during
first install, then handles system-level operations itself. This
design means the same setup code path runs in both production
installs and local debug environments.

The maintainer script binary reads `DPKG_ROOT` from the
environment for alternate-root installs. When set, all paths
resolve under the alternate root and PATH is adjusted to find
mock commands (see mock-commands.md). When unset, commands
execute normally. The same code path runs in both modes -- no
branches are skipped.

Postfix files are never modified by the package. The postinst
prints specific guidance (current values alongside suggested
changes) and waits for the administrator to apply them before
proceeding. The postrm does the same on purge.



## Package Metadata

| Field        | Value                                                 |
|--------------|-------------------------------------------------------|
| Package      | `alias-sync`                                          |
| Section      | mail                                                  |
| Priority     | optional                                              |
| Architecture | per build target (amd64, arm64, etc.)                 |
| Depends      | `postfix`                                             |
| Maintainer   | Kent Borg <kentborg@borg.org>                         |
| Description  | E-mail alias synchronization for dual Postfix servers |

The package name uses hyphens per Debian convention. The binary
name is `alias_sync`, which comes from the `name` field in
`[package]` in Cargo.toml -- not a separate field. If the Cargo
package name changes, the binary name changes with it, consistent
with the project convention of never hardcoding the program name.

The extended description (visible via `dpkg --info` and `apt
show`) notes that maintainer scripts are compiled Rust binaries
with source included in `/usr/share/doc/alias-sync/`.

Code blocks below use these placeholders to mark values that
must be derived from Cargo.toml at build time, not hardcoded:

- `<PKG_NAME>` -- the package name (currently `alias_sync`)
- `<CONFIG_DIR>` -- `/etc/<PKG_NAME>`
- `<VAR_LIB_DIR>` -- `/var/lib/<PKG_NAME>`
- `<BASE_PATH_ENV>` -- environment variable name: `<PKG_NAME>` uppercased,
  hyphens replaced by underscores, plus `_BASE_PATH`
  (currently `ALIAS_SYNC_BASE_PATH`)

The user/group name and the systemd service name also derive
from `<PKG_NAME>`. The implementation mechanism (shell variable,
build-time template, etc.) is a coding-stage decision.


## cargo-deb Configuration

In `Cargo.toml`:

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
    ["target/release/<PKG_NAME>", "usr/sbin/", "755"],
    ["packaging/<PKG_NAME>.service", "lib/systemd/system/", "644"],
    ["packaging/README.maintainer-scripts", "usr/share/doc/alias-sync/", "644"],
    ["src/bin/maintainer_scripts.rs", "usr/share/doc/alias-sync/source/", "644"],
    ["src/modules/installation.rs", "usr/share/doc/alias-sync/source/", "644"],
]
```

The `maintainer-scripts` directory contains the compiled
`maintainer_scripts` binary copied as `postinst`, `prerm`, and
`postrm`. These are build artifacts, not source files -- the
build process populates this directory before running `cargo deb`.
See "Build Instructions" below.

Note: `config.toml` is not shipped as a package asset. It is
generated by the `setup` subcommand.


## Source Tree Layout

```
packaging/
├── <PKG_NAME>.service                # systemd unit file
├── README.maintainer-scripts         # explains binary scripts
└── scripts/                          # populated by build process
    ├── postinst                      # copy of maintainer_scripts binary
    ├── prerm                         # copy of maintainer_scripts binary
    └── postrm                        # copy of maintainer_scripts binary
```

The files in `packaging/scripts/` are build artifacts. They are
copies of the compiled `maintainer_scripts` binary, placed there
by the build process before `cargo deb` packages them. They
are not checked into version control.


## Installed Files

### Shipped by the package

| Path                                                      | Type   | Permissions |
|-----------------------------------------------------------|--------|-------------|
| `/usr/sbin/alias_sync`                                    | binary | 755         |
| `/lib/systemd/system/alias_sync.service`                  | unit   | 644         |
| `/usr/share/doc/alias-sync/README.maintainer-scripts`     | doc    | 644         |
| `/usr/share/doc/alias-sync/source/maintainer_scripts.rs`  | doc    | 644         |
| `/usr/share/doc/alias-sync/source/installation.rs`        | doc    | 644         |

### Created by `setup` subcommand (first install only)

| Path                                  | Permissions                     |
|---------------------------------------|---------------------------------|
| `/etc/alias_sync/config.toml`         | 640 `root:alias_sync` (*)       |
| `/etc/alias_sync/server.key`          | 600 `alias_sync:alias_sync` (*) |
| `/etc/alias_sync/server.crt`          | 644 `alias_sync:alias_sync` (*) |
| `/var/lib/alias_sync/auto_aliases`    | 644 `alias_sync:alias_sync` (*) |
| `/var/lib/alias_sync/auto_aliases.db` | (postalias output)              |

(*) The `setup` subcommand creates files owned by the calling
user. The postinst fixes ownership to alias_sync afterward.
In debug environments, files are owned by the developer.

### Created by administrator

| Path                       | Permissions                     | Notes                   |
|----------------------------|---------------------------------|-------------------------|
| `/etc/alias_sync/peer.crt` | 644 `alias_sync:alias_sync` (*) | Copied from peer server |

(*) After copying peer.crt from the peer server, set ownership
and permissions to match server.crt. The daemon's cert-watch
thread reads this file; the production installation flow
(below) includes the required `chown` and `chmod`.


## systemd Unit File

```ini
[Unit]
Description=Alias Sync Daemon
After=network.target postfix.service

[Service]
Type=simple
ExecStart=/usr/sbin/<PKG_NAME> daemon
User=<PKG_NAME>
Group=<PKG_NAME>
RuntimeDirectory=<PKG_NAME>
Restart=on-failure
RestartSec=5

# Hardening
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=true
PrivateTmp=true
PrivateDevices=true
ProtectKernelTunables=true
ProtectKernelModules=true
ProtectControlGroups=true
RestrictSUIDSGID=true
RestrictNamespaces=true
LockPersonality=true
MemoryDenyWriteExecute=true
RestrictRealtime=true
SystemCallArchitectures=native
ReadWritePaths=<VAR_LIB_DIR>
ReadOnlyPaths=<CONFIG_DIR>

[Install]
WantedBy=multi-user.target
```

`RuntimeDirectory=<PKG_NAME>` creates `/run/<PKG_NAME>/` with
correct ownership when the service starts. This replaces the need
to create `/var/run/` directories during installation. (On modern
systems `/var/run` is a symlink to `/run` on tmpfs and does not
survive reboot.)

The hardening directives lock down the daemon's environment:
`ProtectSystem=strict` makes the filesystem read-only except
paths listed in `ReadWritePaths`; `ReadOnlyPaths` ensures the
config directory is accessible but not writable. The daemon
can still execute Postfix tools (`postalias`, `postconf`,
`sendmail`) because `/usr/sbin` is readable under `strict`.
Network access (listen + outbound to peer) is unrestricted;
`PrivateNetwork` is deliberately not used.


## The `setup` Subcommand

The core setup logic lives in the binary, not in maintainer
scripts. See cli.md for the full interface specification. Summary:

```
alias_sync [--base-path <PATH>] setup [--listen-port <PORT>] [--peer-address <ADDR>]
```

What it does (all paths resolved via `--base-path`):

1. Create CONFIG_DIR and VAR_LIB_DIR if they don't exist.
2. Write `config.toml` if it doesn't exist. Values come from
   arguments; if arguments are omitted and stdin is a terminal,
   prompt interactively.
3. Generate `server.key` and `server.crt` if they don't exist.
4. Create empty `auto_aliases` if it doesn't exist.
5. Run `postalias` on the alias file (found via PATH; see
   mock-commands.md).

What it does NOT do (handled by the maintainer script binary
during package installation):

- Create Unix users or groups.
- Fix file ownership to the service user.
- Configure Postfix.
- Manage systemd services.


## The `maintainer_scripts` Binary Target

A separate binary target in the binary crate, kept small by
depending only on the constants and installation modules:

```toml
# Cargo.toml
[[bin]]
name = "maintainer_scripts"
path = "src/bin/maintainer_scripts.rs"
```

This binary is NOT included in the `cargo-deb` assets as an
installed file. Instead, the build process copies it into
`packaging/scripts/` as `postinst`, `prerm`, and `postrm`,
where cargo-deb packages them into the deb control archive.

The binary dispatches on `argv[0]`:

```rust
fn main() -> Result<()> {
    let name = std::env::args()
        .next()
        .and_then(|a| PathBuf::from(a).file_name()
            .map(|n| n.to_string_lossy().into_owned()));

    match name.as_deref() {
        Some("postinst") => phase_postinst(std::env::args().skip(1)),
        Some("prerm") => phase_prerm(std::env::args().skip(1)),
        Some("postrm") => phase_postrm(std::env::args().skip(1)),
        _ => {
            eprintln!("maintainer_scripts: invoke as postinst, prerm, or postrm");
            std::process::exit(1);
        }
    }
}
```

When invoked directly as `maintainer_scripts` (not via a
dpkg-installed copy), it prints usage information listing the
supported script names.

The binary shares constants and types with the main binary and
mock_commands via the crate's lib.rs, but does not link against
TLS or sync protocol dependencies. It needs only: path
constants, command execution helpers, DPKG_ROOT handling, and
the installation module.


### DPKG_ROOT Handling

The binary reads `DPKG_ROOT` from the environment. When set
(alternate-root installs for debug and testing):

1. Derive `base_path` from DPKG_ROOT.
2. Prepend `{base_path}/usr/sbin` and `{base_path}/usr/bin`
   to PATH so that external commands resolve to mocks (see
   mock-commands.md).
3. Resolve all file paths under the alternate root.
4. Export `<BASE_PATH_ENV>` so that `alias_sync setup` and
   mock commands inherit the correct root.

When `DPKG_ROOT` is unset (production), paths resolve to their
absolute locations and commands execute normally. The same code
path runs in both modes -- no branches are skipped.

This is the same PATH-prepending mechanism used by the main
binary at runtime (see mock-commands.md "How Commands Are
Found"). The maintainer script binary and the main binary
use the same approach so that all external command calls
resolve consistently.


## Maintainer Script Behavior

### postinst

dpkg calls the postinst with: `configure [old-version]`
for install/upgrade, or `abort-upgrade old-version` for
failure recovery.

#### First install (configure, no old-version)

1. **Create service user and group.** Check whether the user
   exists (`getent passwd <PKG_NAME>`). If not, create it
   with `adduser --system --group --no-create-home
   --home /nonexistent <PKG_NAME>`.

   The `adduser` flags are correct for Debian bookworm:
   `--system` creates a system user with shell
   `/usr/sbin/nologin`, `--group` creates a matching system
   group (without it, the primary group defaults to `nogroup`),
   and `--no-create-home --home /nonexistent` is explicit
   about the default.

2. **Run setup subcommand.** Invoke `alias_sync setup` with
   `--base-path` derived from DPKG_ROOT (or `/` if unset).
   Pass `--listen-port` and `--peer-address` from the
   `LISTEN_PORT` and `PEER_ADDRESS` environment variables
   (defaults to 8001 and localhost:8001 if not set).
   Under DPKG_ROOT, the binary path resolves under the alternate root.

3. **Fix ownership to service user.** Set ownership and
   permissions on all created files:

   | Path                          | Owner:Group             | Mode |
   |-------------------------------|-------------------------|------|
   | `CONFIG_DIR`                  | `root:<PKG_NAME>`       | 750  |
   | `CONFIG_DIR/config.toml`      | `root:<PKG_NAME>`       | 640  |
   | `CONFIG_DIR/server.key`       | `<PKG_NAME>:<PKG_NAME>` | 600  |
   | `CONFIG_DIR/server.crt`       | `<PKG_NAME>:<PKG_NAME>` | 644  |
   | `VAR_LIB_DIR`                 | `<PKG_NAME>:<PKG_NAME>` |      |
   | `VAR_LIB_DIR/auto_aliases`    | `<PKG_NAME>:<PKG_NAME>` |      |
   | `VAR_LIB_DIR/auto_aliases.db` | `<PKG_NAME>:<PKG_NAME>` |      |

4. **Guided Postfix configuration.** Query current Postfix
   settings, print required changes, and wait for the
   administrator. (See "Postfix Configuration Guidance" below.)

5. **Enable and start service.** Run `systemctl daemon-reload`,
   `systemctl enable <PKG_NAME>`, `systemctl start <PKG_NAME>`.

6. **Print remaining steps.** (See below.)

#### Upgrade (configure, with old-version)

Run `systemctl daemon-reload` and `systemctl restart <PKG_NAME>`.

#### Example output (first install)

```
Adding system user 'alias_sync' (UID 999) ...
Creating /data/.../etc/alias_sync/
Creating /data/.../var/lib/alias_sync/
Writing /data/.../etc/alias_sync/config.toml
Generating certificates (CN=alias-sync-myhost.local)
Creating /data/.../var/lib/alias_sync/auto_aliases

=== Postfix configuration required ===
1. alias_maps -- add our alias file
   Current:   hash:/etc/aliases
   Suggested: hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases
   ...

postfix/postfix-script: refreshing the Postfix mail system
Created symlink /etc/systemd/system/multi-user.target.wants/alias_sync.service ...
```

The output looks like a production install. Mock commands mimic
the console output of the real commands (real `chown`/`chmod`
are silent, real `adduser` prints a creation message, etc.).
The detailed record of every command with full arguments is
in `mock_commands.log` for inspection. See mock-commands.md.

#### Remaining steps (printed after first production install)

```
=== alias-sync: remaining setup ===

1. Exchange certificates with peer server
   Copy this server's <CONFIG_DIR>/server.crt
   to the peer server as <CONFIG_DIR>/peer.crt,
   and vice versa.

   The daemon is running and will detect peer.crt
   automatically. No restart needed.

2. Ensure both servers' ports are reachable

   THIS server listens on port {listen_port}.
   The peer ({peer_host}) must be able to connect here.
   -> open port {listen_port} inbound on this server.

   The PEER server listens on port {peer_port}.
   This server must be able to connect to {peer_address}.
   -> open port {peer_port} inbound on the peer server.

   Check on-host firewalls (ufw, nftables, etc.) and any
   NAT/router between the two servers.

3. Add users to the <PKG_NAME> group for CLI access:
   sudo adduser USERNAME <PKG_NAME>

4. Verify with: <PKG_NAME> status
   Run on both servers after completing all steps.
   If the peer is unreachable, check the firewall first.
```


### prerm

dpkg calls the prerm with: `remove`, `upgrade`, or
`deconfigure`.

For all actions: stop and disable the service. Failure to
stop or disable is not fatal (the service may already be
stopped or not yet enabled):

- `systemctl stop <PKG_NAME>` (ignore failure)
- `systemctl disable <PKG_NAME>` (ignore failure)


### postrm

dpkg calls the postrm with: `purge`, `remove`, `upgrade`,
`failed-upgrade`, `abort-install`, `abort-upgrade`, or
`disappear`.

#### purge

1. **Remove config and generated files.** Delete
   `config.toml`, `server.key`, `server.crt`, `peer.crt`
   from CONFIG_DIR. Remove the directory if empty.

2. **Remove data files.** Delete `auto_aliases` and
   `auto_aliases.db` from VAR_LIB_DIR. Delete transaction
   files (`staged.*` and `sent.*` per application.md).
   Remove the directory if empty.

3. **Remove service user, then group.** Run
   `deluser --quiet --system <PKG_NAME>`, then
   `delgroup --quiet --system <PKG_NAME>`. deluser does not
   remove the primary group; a separate delgroup call is
   needed (user first, then group). Failure is not fatal
   (user may already be removed).

4. **Print Postfix cleanup guidance.** (See "Postfix
   Configuration Guidance" below.)

#### Other actions

No action needed for remove, upgrade, failed-upgrade,
abort-install, abort-upgrade, or disappear.


## Postfix Configuration Guidance

### On first install

The postinst queries Postfix with `postconf -h`, prints all
required changes, then waits for the administrator to apply
them before continuing. Under `DPKG_ROOT`, `postconf` resolves
to a mock that returns canned values (see mock-commands.md),
so the guidance logic executes and its output can be verified.

The output is structured as a single block of instructions
followed by one prompt:

```
=== Postfix configuration required ===

1. alias_maps -- add our alias file

   Current:   hash:/etc/aliases
   Suggested: hash:/etc/aliases, hash:<VAR_LIB_DIR>/auto_aliases
   Run: sudo postconf "alias_maps = hash:/etc/aliases, hash:<VAR_LIB_DIR>/auto_aliases"

2. alias_database -- same change

   Current:   hash:/etc/aliases
   Suggested: hash:/etc/aliases, hash:<VAR_LIB_DIR>/auto_aliases
   Run: sudo postconf "alias_database = hash:/etc/aliases, hash:<VAR_LIB_DIR>/auto_aliases"

3. transport_maps -- add our transport file

   Current:   (empty)
   Suggested: hash:/etc/postfix/transport
   Run: sudo postconf "transport_maps = hash:/etc/postfix/transport"

4. Add to /etc/postfix/master.cf:

   alias_handler  unix  -  n  n  -  -  pipe
       flags=F user=<PKG_NAME>
       argv=/usr/sbin/<PKG_NAME> pipe
       --sasl-user ${sasl_username}
       --sender ${sender}
       --recipient ${recipient}

5. Add to /etc/postfix/transport (one line per domain):

   makeaddress@your-domain.com    alias_handler:

Please make these changes now, in another terminal.
Press Enter when done (or 's' to skip):
```

Before printing step 5, the postinst checks that the
`makealias_address` constant (`makeaddress`) does not conflict
with an existing Unix username (`getent passwd makeaddress`) or
an existing alias in any file listed by `postconf -h alias_maps`.
If a conflict is found, the postinst prints a warning explaining
the conflict and advises the administrator to resolve it before
proceeding.

Items 1-3 use `postconf -h` to show current values. If a
setting already contains `auto_aliases` (e.g., reinstall after
remove-without-purge), that item is skipped with a note that it
is already configured.

After the administrator presses Enter, the postinst runs
`postmap /etc/postfix/transport` and `postfix reload`.

If the administrator presses 's', the Postfix steps are skipped
with a reminder to do them manually later.

### On purge

The postrm checks whether Postfix still references our files
by querying `postconf -h` for `alias_maps`, `alias_database`,
and `transport_maps`. If any setting still contains
`auto_aliases` or our transport entries, it prints the current
value and the suggested value with ours removed.

If Postfix is not installed (the `postconf` command is not
found), the check is silently skipped.

For `master.cf` and the transport file, the postrm prints:

```
Remove from /etc/postfix/master.cf:
  The alias_handler transport block

Remove from /etc/postfix/transport:
  Any makeaddress@ entries

Then: sudo postmap /etc/postfix/transport && sudo postfix reload
```


## Documentation Assets

The package ships documentation explaining the binary maintainer
scripts, installed to `/usr/share/doc/alias-sync/`:

### README.maintainer-scripts

A plain-text file (shipped from `packaging/README.maintainer-scripts`
in the source tree) explaining:

- That the postinst, prerm, and postrm are compiled Rust
  binaries, not shell scripts.
- Why: all installation logic is in Rust for type safety,
  testability, and consistency with the rest of the program.
- What each script does (brief summary).
- That the Rust source is included alongside this file.

### Source files

The Rust source for the maintainer script binary
(`src/bin/maintainer_scripts.rs`) and the installation module
(`src/modules/installation.rs`) are included so that
administrators can review the installation logic. These are
the actual source files from the build, not generated summaries.


## Certificate Handling at Runtime

The daemon monitors all three certificate files while running,
detecting both initial appearance and subsequent changes. See
mtls-certificates.md "Live Certificate Reloading" for the full
specification. Key points for the installation flow:

- `server.key` and `server.crt` are required at startup (hard
  failure if missing). These are generated during setup so their
  absence indicates a real problem.
- `peer.crt` is optional at startup. If absent, the daemon
  starts in degraded mode and waits for it to appear.
- All three files are monitored for changes via periodic
  `stat()`. When degraded (missing or broken files), the poll
  interval is 5 seconds for fast recovery. When healthy, it
  backs off to 30 seconds. The daemon reloads automatically
  when files change, so neither initial certificate exchange
  nor later certificate rotation requires a daemon restart.
- The daemon never downgrades from a working TLS configuration.
  If files are mid-replacement (one removed, new one not yet in
  place), the old configuration stays active until the new set
  is complete and consistent.


## Testing and Development

The `setup` subcommand and `DPKG_ROOT` support enable two levels
of testing, both exercising the same setup code path as
production.


### Daily development: direct binary

The fastest iteration loop. Call `setup` directly with
`--base-path` to create debug environments without root or dpkg:

```
cargo build
./target/debug/alias_sync --base-path ./data/debug_filesystems/server-a setup \
    --listen-port 8001 --peer-address localhost:8002
./target/debug/alias_sync --base-path ./data/debug_filesystems/server-b setup \
    --listen-port 8002 --peer-address localhost:8001
```

This creates the full directory tree, certificates, config, and
alias file under each debug root. The same Rust code that runs
in production handles all of it.

Start both daemons (they enter degraded mode, waiting for
peer.crt):

```
./target/debug/alias_sync --base-path ./data/debug_filesystems/server-a daemon
./target/debug/alias_sync --base-path ./data/debug_filesystems/server-b daemon
```

Exchange certificates (both daemons detect them within 5
seconds):

```
cp ./data/debug_filesystems/server-a/etc/alias_sync/server.crt \
   ./data/debug_filesystems/server-b/etc/alias_sync/peer.crt
cp ./data/debug_filesystems/server-b/etc/alias_sync/server.crt \
   ./data/debug_filesystems/server-a/etc/alias_sync/peer.crt
```

This exercises the full lifecycle: setup, degraded startup,
certificate detection, healthy operation.

Suggested `just` recipes:

- `just setup-debug` -- runs setup for both instances
- `just dev-a` / `just dev-b` -- starts each daemon
- `just exchange-debug-certs` -- copies certificates
- `just clean-debug` -- removes debug filesystem trees
- `just rotate-debug-certs` -- regenerates one server's certs
  and re-exchanges, testing live reload


### Package testing: dpkg --root

Tests the actual `.deb` package, including the maintainer script
binaries (postinst, prerm, postrm), by installing into an
alternate root:

```
just build-deb
LISTEN_PORT=8001 PEER_ADDRESS=localhost:8002 \
    sudo dpkg --root=./data/debug_filesystems/server-a \
    --install target/debian/alias-sync_*.deb

LISTEN_PORT=8002 PEER_ADDRESS=localhost:8001 \
    sudo dpkg --root=./data/debug_filesystems/server-b \
    --install target/debian/alias-sync_*.deb
```

The postinst detects `DPKG_ROOT` and calls `alias_sync setup`
with `--base-path` set to the alternate root. System-level
commands and Postfix tools resolve to mock commands in the debug
tree (see mock-commands.md).

Environment variables `LISTEN_PORT` and `PEER_ADDRESS` pass
configuration values to the postinst (defaults to 8001 and
localhost:8001 if not set).

Prerequisites: run `just setup-mocks` first to create the mock
command symlinks in the debug filesystem trees.

This tests:
- The `.deb` extracts files to the correct paths
- The postinst runs every step without errors (no branches
  skipped)
- The `setup` subcommand creates the expected directory tree,
  certificates, config, and alias file
- `adduser` is called with the right flags
- `chown`/`chmod` target the right files with the right values
- Postfix guidance runs and produces correct output
- `postalias`, `postmap`, and `postfix reload` are called
  correctly
- `systemctl` operations are called in the right order
- `mock_commands.log` provides an ordered record of every
  external command for inspection

What it does NOT test:
- That real Postfix routes mail or resolves aliases
- That real `adduser` works on the target OS version
- That real `systemctl` enables/starts the service
- Actual file ownership (mock `chown` validates paths and
  owner:group strings but can't set real ownership)


### Production installation flow

For reference, the full production flow across both servers:

1. Install the package on server A. Postinst prompts for
   config, generates certs, walks through Postfix changes,
   starts daemon (degraded mode, waiting for peer.crt).
2. Install the package on server B. Same process.
3. Copy server A's `/etc/alias_sync/server.crt` to server B's
   `/etc/alias_sync/peer.crt`, and vice versa. Set ownership
   to `alias_sync:alias_sync`, mode `644`.
4. Both daemons detect peer.crt and begin normal sync
   operations.


## Upgrade Handling

- **Binary**: replaced by dpkg automatically.
- **systemd unit**: replaced by dpkg. The postinst runs
  `daemon-reload` and restarts the service if it was running.
- **config.toml**: generated by the `setup` subcommand on first
  install. Never touched on upgrade. Removed on purge.
- **Certificates**: not touched on upgrade. They persist from
  first install.
- **Alias file and database**: not touched on upgrade.
- **Service user/group**: not touched on upgrade.


## Build Instructions

Install cargo-deb (one-time):

```
cargo install cargo-deb
```

Build the package:

```
just build-deb
```

The `build-deb` recipe:
1. Builds all binary targets in release mode.
2. Copies the `maintainer_scripts` binary to
   `packaging/scripts/postinst`, `packaging/scripts/prerm`,
   and `packaging/scripts/postrm`.
3. Runs `cargo deb --no-build` (the binaries are already built).

The output `.deb` appears in `target/debian/`.

Running `cargo deb` directly (without the Justfile recipe) will
not work because the maintainer script binaries will not be in
place.


## Relationship to Other Specs

**cli.md** specifies the `setup` subcommand interface used by
the maintainer script binary and debug workflows.

**mock-commands.md** specifies the mock implementations of
system commands (adduser, chown, systemctl, etc.) and Postfix
tools used during debug installs. The maintainer script binary
and the main binary use the same PATH-prepending mechanism to
find mock commands.

**mtls-certificates.md** has been updated: `peer.crt` is
optional at startup (degraded mode), and the daemon monitors all
three certificate files for live reloading. See its "Startup
Validation" and "Live Certificate Reloading" sections.

The binary path is `/usr/sbin/alias_sync` (Debian package
convention). The `master.cf` examples in **email-authentication.md**
and **cli.md** have been updated to reflect this.


## Open Questions

- Confirmed: `adduser --system --group --no-create-home` creates
  both user and group on Debian/bookworm. Shell defaults to
  `/usr/sbin/nologin`, home defaults to `/nonexistent`.
- Confirmed: `deluser --system` does not remove the primary
  group. A separate `delgroup --system` call is needed (user
  first, then group). The postrm handles this.
- Transaction file naming (`staged.*`, `sent.*`) is an
  implementation choice per sync.md. The postrm globs match.
- `just test-deb` uses `sudo dpkg --root=...` (not `fakeroot`).
  `dpkg --root` needs root for its internal operations;
  `fakeroot` is for building packages, not installing them.
- The `maintainer_scripts` binary should be as small as possible.
  It links only the constants and installation modules, avoiding
  heavy dependencies (TLS, sync protocol). The exact dependency
  boundary is a coding-stage decision.
- cargo-deb's `maintainer-scripts` directory accepts binary files
  (dpkg packages them as-is into the control archive). The build
  process must populate this directory before running `cargo deb`.
