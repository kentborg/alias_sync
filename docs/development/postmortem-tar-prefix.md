# Post-mortem: Missing ./ Prefix on Maintainer Scripts

## What happened

The first production install of alias-sync on a Raspberry Pi
appeared to succeed (`dpkg -i` exited 0) but the postinst script
never ran. No `/etc/alias_sync/` directory was created, no service
user, no certificates, no config file. The package was installed
but completely inert.

## Root cause

dpkg requires that maintainer scripts (postinst, prerm, postrm) in
the control archive have paths prefixed with `./` (e.g.,
`./postinst`). The `inject_deb_scripts` tool was writing them as
`postinst` (no prefix).

The Rust `tar` crate's `Header::set_path("./postinst")` silently
strips the `./` prefix. This is a documented behavior of the crate
(it normalizes paths), but it violates dpkg's expectations.

### The fix

Write the path bytes directly into the tar header's `name` field,
bypassing `set_path()`:

```rust
let name_bytes = name.as_bytes();
header.as_old_mut().name[..name_bytes.len()].copy_from_slice(name_bytes);
```

## Why the tests didn't catch it

Three layers of testing existed, and all three missed the bug for
different reasons.

### 1. The .deb structure test (`full_deb_build_pipeline`)

This test unpacked the control archive and checked for the
maintainer scripts. It used the tar crate's `path()` method to
read paths, then normalized them:

```rust
let path = tar_entry.path().unwrap().to_string_lossy().to_string();
let normalized = if path.starts_with("./") {
    path
} else {
    format!("./{path}")
};
```

Two problems conspired:

1. The tar crate's `path()` also strips `./` on read, so even a
   correct `./postinst` would be read back as `postinst`.
2. The normalization code re-added `./` if missing, making both
   correct and incorrect archives pass.

The test was asserting a tautology.

### 2. The dpkg install test (`dpkg_install_and_purge`)

This test used `fakeroot dpkg --root=<tempdir> --force-depends
--force-architecture --force-script-chrootless`. This combination
is more lenient than production `dpkg -i` and executed the
maintainer scripts despite the missing `./` prefix.

Each `--force-*` flag was individually justified (no real root, no
real dependencies, cross-architecture testing), but collectively
they widened the gap between test and production behavior enough
to mask this bug.

### 3. The dual-daemon lifecycle test (`test-dual` and `test-dual-arm64`)

These depend on `dpkg_install_and_purge`-style installation (same
`fakeroot dpkg --root` invocation), so they inherited the same
leniency.

## The test fixes

### Raw header byte assertion

The .deb structure test now reads the path from the raw tar header
bytes instead of using the tar crate's `path()` method, and does
not normalize:

```rust
let raw_name = tar_entry.header().as_old().name;
let raw_path = std::str::from_utf8(
    &raw_name[..raw_name.iter().position(|&b| b == 0).unwrap_or(raw_name.len())]
).unwrap_or("");
```

This catches a missing `./` prefix at build time, before dpkg is
ever involved.

## Lessons

- When a library normalizes data on both write and read, round-trip
  tests pass even when the on-disk format is wrong. Test the raw
  bytes when the format matters to an external consumer.
- Tests that normalize data before asserting defeat their own
  purpose. If the assertion needs normalization to pass, the test
  is not testing what you think it is.
- `--force-*` flags on dpkg accumulate leniency. Each is justified
  individually, but together they can mask real packaging bugs.
  Defense in depth means checking the artifact directly, not only
  through the tool that consumes it.
- This bug could only have been caught by either (a) a real
  `dpkg -i` on a real system, or (b) a byte-level assertion on the
  control archive. We now have (b).
