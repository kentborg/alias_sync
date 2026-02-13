# Replace bash build-deb script with Rust binary

## Context

The `build-deb` recipe in the Justfile currently uses a 28-line bash
script to post-process the .deb produced by cargo-deb — injecting
compiled maintainer scripts (postinst/prerm/postrm) into the control
archive. This is necessary because cargo-deb requires maintainer
scripts to be UTF-8 text, but ours are compiled Rust binaries.

The user's design philosophy: minimize shell scripting to near zero.
The bash script works, but replacing it with a Rust binary is
consistent with how mock_commands and maintainer_scripts are already
Rust binaries instead of shell scripts.

## Files to create/modify

| File | Change |
|------|--------|
| `src/bin/inject_deb_scripts.rs` | New ~130-line binary |
| `Cargo.toml` | Add ar, tar, xz2 deps + [[bin]] entry |
| `Justfile` | Replace bash build-deb with 2-line recipe |

## New dependencies

- `ar = "0.9"` — read/write ar archives (.deb format)
- `tar = "0.4"` — read/write tar archives (control.tar)
- `xz2 = "0.1"` — xz decompression/compression

These are build-tool dependencies only used by inject_deb_scripts.
The alias_sync binary won't reference them (dead code elimination).

## New binary: src/bin/inject_deb_scripts.rs

**Usage**: `inject_deb_scripts <DEB_DIR> <SCRIPTS_BINARY>`

- `DEB_DIR`: directory containing the .deb (e.g., `target/debian/`)
  — finds the newest `alias-sync_*.deb` automatically
- `SCRIPTS_BINARY`: path to the compiled maintainer_scripts binary

**Algorithm**:
1. Find the .deb file in the given directory (glob for
   `alias-sync_*.deb`, pick newest by mtime)
2. Read the .deb as an ar archive into memory
3. For each ar member:
   - `debian-binary` and `data.tar.xz`: keep as-is
   - `control.tar.xz`: decompress with xz2, read as tar, rebuild
     with the three script entries injected, recompress
4. Write all members back to the .deb (overwrite in place)

**Control archive injection**:
- Read all existing tar entries into a Vec (control archives are
  tiny, <10KB)
- Skip any existing `./postinst`, `./prerm`, `./postrm` entries
- Append three new entries with mode 0o755, uid/gid 0, containing
  the scripts binary bytes
- Recompress as xz (matching the original format)

**Error handling**: anyhow::Result, descriptive error messages.
No clap — just parse std::env::args (2 required positional args).

**Structure** (~130 lines):
```
main()                                → parse args, find .deb, orchestrate
find_deb(dir: &Path) -> Result<PathBuf>  → glob for newest .deb
inject_scripts(deb_path, scripts_path)   → ar read/modify/write
process_control_archive(data, scripts)   → xz decompress, tar modify, xz recompress
```

## Justfile change

Replace the 28-line bash recipe (lines 105-133) with:
```just
# Build .deb package for host architecture
build-deb: build-release
    cargo deb --no-build
    ./target/release/inject_deb_scripts target/debian target/release/maintainer_scripts
```

Remove the TODO comment about "Why is this a script".

## Verification

1. `just ci` passes (all existing tests + clippy + fmt)
2. `just build-deb` produces a .deb
3. `dpkg --info target/debian/alias-sync_*.deb` shows postinst/prerm/postrm
4. `dpkg --contents target/debian/alias-sync_*.deb` shows correct file paths
5. Compare .deb output with the bash-script version to confirm equivalence
