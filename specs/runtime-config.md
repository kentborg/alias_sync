# Runtime Configuration and Path Resolution

## Overview

Add runtime configuration with a `--base-path` CLI argument that
allows all standard paths to be relocated under an alternate
root. This enables local development/testing of the dual-server
architecture without modifying production path constants.


## 1. Constants Module Changes (`src/modules/constants.rs`)

- Rename `ETC_DIR` to `CONFIG_DIR`
- Change all constants from `pub` to `pub(crate)` (they should only be accessed via Config)
- No other changes - paths remain compile-time constants with leading `/`

## 2. Config Module (`src/modules/config.rs`)

**Struct:**
```rust
pub struct Config {
    base_path: PathBuf,  // from CLI, not config file
    listen_port: u16,
    peer_address: String,
}
```

**Config file format (TOML):**
```toml
listen_port = 8001
peer_address = "localhost:8002"
```

Note: `base_path` is NOT in the config file (chicken-and-egg problem).

**Methods:**

- `Config::load(base_path: &Path) -> Result<Self>` - Resolves config
  file path using base_path, reads and parses TOML, stores base_path
  in struct

- `resolve_path(&self, path: &str) -> PathBuf` - Strips leading `/`
  from path, joins with base_path

- Accessor methods that call `resolve_path()` with corresponding
  constant:
  - `config_dir() -> PathBuf` (CONFIG_DIR)
  - `var_lib_dir() -> PathBuf` (VAR_LIB_DIR)
  - `alias_file() -> PathBuf` (ALIAS_FILE_PATH)
  - `server_pid_file() -> PathBuf` (SERVER_PID_PATH)
  - `client_pid_file() -> PathBuf` (CLIENT_PID_PATH)

- `validate(&self) -> Result<(), Vec<ConfigError>>` - Checks all
  required paths exist and are accessible (see section 5)

- `ensure_directories(&self) -> Result<()>` - Creates directories that
  can be auto-created (see section 5)

## 3. CLI (`src/main.rs`)

Add `clap` dependency and implement:

```rust
#[derive(Parser)]
#[command(author, version, about)]
struct Cli {
    /// Base path for all file locations (default: /)
    #[arg(short = 'b', long, default_value = "/")]
    base_path: PathBuf,

    /// Initialize directory structure
    #[arg(long)]
    init: bool,
}
```

**Startup sequence:**
1. Parse CLI args
2. If `--init`, create directory structure under base_path, then exit
3. Load config from `{base_path}/etc/alias_sync/config.toml`
4. Validate all paths
5. Proceed with normal operation

## 4. Debug Build Safety

In debug builds (`#[cfg(debug_assertions)]`), if `base_path` is `/`, the
program prints an error and exits. This prevents accidentally running a
debug build against production system paths.

```rust
#[cfg(debug_assertions)]
if cli.base_path == Path::new("/") {
    eprintln!("Error: Debug build requires explicit --base-path.");
    eprintln!("Use --base-path ./test-data-a for development.");
    eprintln!("For production, use a release build.");
    std::process::exit(1);
}
```

This check is compiled out entirely in release builds, which default to
`base_path = "/"` as expected for production.

## 5. Path Resolution Examples

| Constant                                           | base_path = `/`                  | base_path = `./test-data-a`                   |
|----------------------------------------------------|----------------------------------|-----------------------------------------------|
| CONFIG_DIR (`/etc/alias_sync`)                     | `/etc/alias_sync`                | `./test-data-a/etc/alias_sync`                |
| VAR_LIB_DIR (`/var/lib/alias_sync`)                | `/var/lib/alias_sync`            | `./test-data-a/var/lib/alias_sync`            |
| SERVER_PID_PATH (`/var/run/alias_sync_server.pid`) | `/var/run/alias_sync_server.pid` | `./test-data-a/var/run/alias_sync_server.pid` |

## 6. Validation and Initialization

**validate() checks:**

| Path                | Check                                                               |
|---------------------|---------------------------------------------------------------------|
| Config file         | Exists, readable (already loaded, but include in validation report) |
| CONFIG_DIR          | Exists, readable                                                    |
| mTLS key files      | Exist, readable (future - when mTLS is implemented)                 |
| VAR_LIB_DIR         | Exists, writable                                                    |
| Parent of PID files | Exists, writable                                                    |

**ensure_directories() creates (with `--init`):**

- `{base_path}/etc/alias_sync/`
- `{base_path}/var/lib/alias_sync/`
- `{base_path}/var/run/`

Does NOT create: config file, mTLS keys (user must provide these).

**Behavior:**

- `--init` creates directories then exits (works with any base_path)
- Normal startup validates; errors list all problems with actionable messages

## 7. Development/Test Setup

**Directory structure for local testing:**
```
./test-data-a/
├── etc/alias_sync/
│   └── config.toml      # listen_port=8001, peer_address="localhost:8002"
├── var/lib/alias_sync/
│   └── auto_aliases     # created on first write
└── var/run/             # PID files created at runtime

./test-data-b/
├── etc/alias_sync/
│   └── config.toml      # listen_port=8002, peer_address="localhost:8001"
├── var/lib/alias_sync/
└── var/run/
```

**Running two test instances:**
```bash
alias_sync --base-path ./test-data-a
alias_sync --base-path ./test-data-b
```

## 8. Dependencies to Add (`Cargo.toml`)

```toml
[dependencies]
clap = { version = "4", features = ["derive"] }
toml = "0.8"
```

Also add `description` field in `[package]` section for clap's `#[command(about)]`.

## 9. Files Changed

1. `Cargo.toml` - Add dependencies, add description
2. `src/modules/constants.rs` - Rename ETC_DIR to CONFIG_DIR, change to pub(crate)
3. `src/modules/config.rs` - Implement Config struct, loading, validation
4. `src/main.rs` - Add clap CLI, startup sequence
