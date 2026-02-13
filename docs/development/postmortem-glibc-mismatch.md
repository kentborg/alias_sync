# Post-Mortem: glibc Version Mismatch on Production Install

## Version

1.0.1 (fixed in 1.0.2)


## Symptom

`dpkg -i` on a Raspberry Pi 4 (Debian bookworm) failed during
postinst:

    /var/lib/dpkg/info/alias-sync.postinst: /lib/aarch64-linux-gnu/libc.so.6:
    version `GLIBC_2.39' not found (required by /var/lib/dpkg/info/alias-sync.postinst)

The binary was linked against glibc 2.39 (from the build machine
running Debian trixie), but the target system only had glibc 2.36
(Debian bookworm).


## Root Cause

Cross-compilation with `--target aarch64-unknown-linux-gnu` produces
a dynamically linked binary that depends on the build machine's
glibc version. The build machine (Debian trixie/testing) has a
newer glibc than the target servers (Debian bookworm/stable).

This affects both the main binary and the maintainer scripts binary
(which is what postinst actually is).


## Why Testing Missed It

The arm64 test (`test-dual-arm64`) runs arm64 binaries on the build
machine via qemu-user-static. The emulated binary uses the host's
glibc (via `libc6:arm64` multiarch package), which is the same
trixie glibc 2.39 the binary was linked against. The version
mismatch only appears on a machine with an older glibc.

This is a fundamental limitation of qemu-user-static testing: it
tests the architecture but not the target system's library versions.


## Fix

Switched the cross-compilation target from `aarch64-unknown-linux-gnu`
to `aarch64-unknown-linux-musl`. The musl target produces a fully
statically linked binary with no glibc dependency at all.

Changes:
- `.cargo/config.toml`: added musl target linker config
- `Justfile`: all arm64 recipes use musl target
- `tests/binary_integration.rs`: updated binary path
- `docs/installation.md`: updated target name

The existing `aarch64-linux-gnu-gcc` cross-linker works for musl
targets too — Rust's musl target includes its own copy of musl libc
and handles the static linking internally.


## Verification

    $ file target/aarch64-unknown-linux-musl/release/alias_sync
    ELF 64-bit LSB executable, ARM aarch64, ... statically linked ...

The `test-dual-arm64` test passes with the musl binary. Since the
binary is fully static, the glibc version on the target system is
irrelevant.


## Lesson

Cross-compilation to `*-linux-gnu` targets creates an implicit
dependency on the build machine's glibc version. For binaries that
must run on older distributions, use musl (`*-linux-musl`) for
fully static linking. The qemu-user-static test environment cannot
catch glibc version mismatches because it shares the host's
libraries.
