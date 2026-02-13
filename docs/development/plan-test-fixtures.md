# Plan: Seeded Test Alias File Generator

## Context

The `test-dual` integration test currently starts both daemons with empty alias files. Real servers will have existing aliases accumulated over time. A ~15KiB starting file with a mix of legacy entries, conforming entries, stray comments, extra blank lines, and varying description lengths would:
1. Exercise the sync protocol with realistic data volumes
2. Verify that existing content survives round-trip parse/serialize during sync transactions
3. Be reusable in unit tests for parse, serialize, fingerprint, and normalize modules

## Approach

### 1. Add `test-support` feature to alias-file crate

**File: `crates/alias-file/Cargo.toml`**
- Add `rand` as an optional dependency (with `small_rng` feature for seedable RNG)
- Add `test-support` feature that enables `rand`

### 2. Create generator module

**New file: `crates/alias-file/src/test_fixtures.rs`**

Expose via `lib.rs` behind `#[cfg(feature = "test-support")]`.

Public function: `generate_test_alias_file(seed: u64) -> String`

Uses `SmallRng::seed_from_u64(seed)` for reproducibility. Generates ~15KiB containing:
- Realistic header (program name comment block, a few blank lines)
- ~40-60 conforming entries with metadata (varying dates 2020-2026, descriptions from a word pool, 1-4 targets each, occasional extra_fields)
- ~10-15 legacy entries (no metadata comment, just `name: targets`)
- ~5 stray comments (not matching metadata format)
- Random extra blank lines between some entries
- A few entries with longer descriptions (100-300 chars)
- A couple entries with many targets (5-8)
- Valid alias names using allowed special characters (dots, hyphens, plus signs)

The generated text is valid — it round-trips through `parse()` → `serialize()` without data loss (though order/formatting normalizes).

### 3. Enable feature in workspace root

**File: `Cargo.toml` (workspace root)**
- Add `alias-file` with `test-support` feature as a dev-dependency so integration tests can use it

### 4. Add unit tests using the generator

**File: `crates/alias-file/src/test_fixtures_tests.rs`** (following companion convention)

Tests:
- Generated output is deterministic (same seed → same output)
- Generated output is ~15KiB (within 12-18KiB range)
- Round-trip: `parse(generated) → serialize() → parse()` produces identical structure
- Contains both conforming and legacy entries (count checks)
- No parse warnings of error severity (orphaned metadata is fine if intentional)

### 5. Use in existing alias-file unit tests

Add a few tests in existing `_tests.rs` files that parse the generated file and exercise operations (fingerprint, contains_alias, alias_count, find_entry) on larger data.

### 6. Pre-populate test-dual alias files

**File: `tests/binary_integration.rs`**

After `install_server_via_dpkg()` creates each server's filesystem, overwrite the empty alias file with the generated content (same content on both servers, since they should start consistent). Then the test proceeds as before — adding new aliases on top of existing data.

Update the final consistency check to verify both files contain the original entries plus the newly added ones.

## Files to modify

| File | Change |
|------|--------|
| `crates/alias-file/Cargo.toml` | Add `rand` optional dep, `test-support` feature |
| `crates/alias-file/src/lib.rs` | Conditional `pub mod test_fixtures` |
| `crates/alias-file/src/test_fixtures.rs` | **New** — the generator |
| `crates/alias-file/src/test_fixtures_tests.rs` | **New** — unit tests for the generator |
| `Cargo.toml` (root) | Add alias-file dev-dep with `test-support` |
| `tests/binary_integration.rs` | Pre-populate alias files in test-dual |

## Verification

1. `cargo test -p alias-file --features test-support` — generator unit tests pass
2. `just test` — all existing tests still pass
3. `just lint` — no new warnings
4. `just test-dual` — dual daemon test passes with pre-populated files
5. Manual: print generated file, eyeball it for realism
