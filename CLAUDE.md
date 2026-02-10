# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when
working with code in this repository.

## Project Overview

This is a Rust project for managing e-mail aliases across two
geographically separated mail servers running Postfix and
Dovecot. Users can create new aliases on-the-fly by sending specially
formatted e-mails.

Note the human spells it "e-mail" to reflect how everyone pronounces
the word.

### Key Constraints

- **Dual-server architecture**: Both servers must be up and
  communicating for alias creation to succeed
- **No Dovecot lock-in**: Avoid Dovecot-specific features; IMAP server
  may change later
- **Do not push to public repos** the human will do that.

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
- Use `anyhow`/`thiserror` for error handling (no `unwrap()` or `expect()` in
  production; clippy denies both). Avoid `[]` indexing -- use `.get()`,
  `.first()`, `.last()`, iterators, or slice patterns instead. Clippy denies
  `indexing_slicing`; if indexing is truly necessary, use a local
  `#[allow(clippy::indexing_slicing)]` with a comment explaining why.
- Use `log` facade with `syslog` backend
- Use `serde` for serialization (metadata in alias files)
- Never hardcode the program name; use `env!("CARGO_PKG_NAME")` or
  the constants module. The name originates in `Cargo.toml`.

## Development Environment

- **IMPORTANT**: Claude Code runs as user `claude` with home
  directory `/home/claude/`. Never assume paths under
  `/home/kentborg/`. The human user runs as `kentborg`. Shared
  files (e.g., `target/`) can have ownership/permission conflicts.
  Lock files and caches created by one user may be inaccessible to
  the other.

## Output Preferences

- Minimize code blocks and complex formatting.
- Plain text preferred; terminal has color issues.
- Ignore emacs backup files unless I am looking for something I
  have lost.

## Git Workflow

- Never commit new code without first running `cargo fmt`.
- Always stop before staging files so the human can review changes.
- Commit `cargo fmt` changes of existing code in their own separate commit.


## Silly User Goal

This program needs to be absolutely correct because I have lofty
goals. I think this form of development is powerful and I want to
demonstrate that with what might be considered stunt.

I want this program to be complete and to work correctly the
first time I run it.

Which means it also needs to install correctly the first time I
install it. (And installation is in some way harder than normal
code.)

This will be two phase: I'll install and run in debug mode on my
development machine. I want that to work.

Once I am pleased that it worked first time, I then want to cross
compile to arm64 and have that install and run correctly on my two
Raspberry Pi 4 e-mail servers, physically located 3,000 miles away
from each other.
