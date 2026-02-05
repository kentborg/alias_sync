# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when
working with code in this repository.

## Project Overview

This is a Rust project for managing email aliases across two
geographically separated mail servers running Postfix and
Dovecot. Users can create new aliases on-the-fly by sending specially
formatted emails.

### Key Constraints

- **Dual-server architecture**: Both servers must be up and
  communicating for alias creation to succeed
- **No Dovecot lock-in**: Avoid Dovecot-specific features; IMAP server
  may change later
- **Security through obscurity (temporary)**: Initial implementation
  uses non-public email format; will be replaced with proper security
  (SSL/public keys)
- **Do not push to public repos** until secure mechanism replaces
  email-based alias creation

### Postfix Integration

Aliases are stored in a separate file (not `/etc/aliases`) with this format:
- Standard alias file syntax
- Adjacent comment lines contain serialized metadata (date, description, etc.)
- Metadata format must be: compact, human-readable/editable, extensible for future fields

## Build Commands

This project uses `just` (a command runner) for common tasks:

```bash
just build          # Build debug
just build-release  # Build release
just run            # Run release mode
just dev            # Run debug mode
```

## Testing

```bash
just test                    # Run all tests
just test-verbose            # Run tests with output (--nocapture)
just test-pattern PATTERN    # Run tests matching pattern
just coverage                # Generate HTML coverage report (requires cargo-tarpaulin)
```

## Code Quality

```bash
just fmt        # Format code
just lint       # Run clippy with -D warnings
just check      # Quick syntax check without building
just ci         # Run all CI checks (fmt-check, lint, test, doc-check)
```

## Directory Structure

```
rust-project/
├── src/               # Source code
│   ├── main.rs        # Binary entry point
│   ├── lib.rs         # Library entry point
│   ├── bin/           # Additional binary targets
│   ├── modules/       # Application modules
│   │   ├── mod.rs
│   │   ├── config.rs
│   │   └── utils.rs
│   └── tests/         # Integration tests
├── specs/             # Design specifications
│   └── ignore/        # Obsolete, fragmentary, misleading, etc.
├── tests/             # Additional integration tests
├── benches/           # Benchmarks
├── examples/          # Usage examples
├── docs/              # Documentation
├── assets/            # Static assets
├── target/            # Build artifacts (gitignored)
├── Cargo.toml         # Project manifest
├── Cargo.lock         # Dependency lock file
└── README.md          # Project documentation
```

## Project Standards

- Rust edition 2024
- Use `anyhow`/`thiserror` for error handling (no `unwrap()` in production)
- Use `tracing` for structured logging
- Use `serde` for serialization (metadata in alias files)

## Development Environment

- The human user runs as `kentborg`; Claude Code runs as `claude`.
  Shared files (e.g., `target/`) can have ownership/permission
  conflicts. Lock files and caches created by one user may be
  inaccessible to the other.

## Output Preferences

- Minimize code blocks and complex formatting.
- Plain text preferred; terminal has color issues.
- Ignore emacs backup files unless I am looking for something I
  have lost.

## Git Workflow

- Always stop before staging files so the human can review changes.
- Commit `cargo fmt` changes in their own separate commit.
