# Local Variables:
# mode: makefile
# End:

# Rust Claude Code Template - Justfile
# Quick development commands for Rust projects

# Default recipe - show available commands
default:
    @just --list

# Development commands
alias d := dev
alias r := run
alias t := test
alias c := check
alias f := fmt
alias l := lint

# === DEVELOPMENT ===

# Run the project in development mode (uses server-a)
dev:
    cargo run -- --base-path ./data/debug_filesystems/server-a daemon

# Run test instance A (port 8001, peers with B)
dev-a:
    cargo run -- --base-path ./data/debug_filesystems/server-a daemon

# Run test instance B (port 8002, peers with A)
dev-b:
    cargo run -- --base-path ./data/debug_filesystems/server-b daemon

# Run the project with hot reloading
watch:
    cargo watch -x run

# Run the project in release mode
run:
    cargo run --release

# Run with all features enabled
run-all:
    cargo run --all-features

# Create mock command symlinks in debug filesystem trees
setup-mocks: build
    ./target/debug/mock_commands setup

# Run setup for both debug instances
setup-debug: build setup-mocks
    ./target/debug/alias_sync --base-path ./data/debug_filesystems/server-a setup --listen-port 8001 --peer-address localhost:8002
    ./target/debug/alias_sync --base-path ./data/debug_filesystems/server-b setup --listen-port 8002 --peer-address localhost:8001

# Copy certificates between debug instances
exchange-debug-certs:
    cp ./data/debug_filesystems/server-a/etc/alias_sync/server.crt ./data/debug_filesystems/server-b/etc/alias_sync/peer.crt
    cp ./data/debug_filesystems/server-b/etc/alias_sync/server.crt ./data/debug_filesystems/server-a/etc/alias_sync/peer.crt

# Remove debug filesystem trees (preserves git-tracked files)
clean-debug:
    rm -rf ./data/debug_filesystems/server-a/etc/alias_sync/server.key
    rm -rf ./data/debug_filesystems/server-a/etc/alias_sync/server.crt
    rm -rf ./data/debug_filesystems/server-a/etc/alias_sync/peer.crt
    rm -rf ./data/debug_filesystems/server-b/etc/alias_sync/server.key
    rm -rf ./data/debug_filesystems/server-b/etc/alias_sync/server.crt
    rm -rf ./data/debug_filesystems/server-b/etc/alias_sync/peer.crt
    rm -rf ./data/debug_filesystems/server-a/var/lib/alias_sync/auto_aliases
    rm -rf ./data/debug_filesystems/server-a/var/lib/alias_sync/auto_aliases.db
    rm -rf ./data/debug_filesystems/server-b/var/lib/alias_sync/auto_aliases
    rm -rf ./data/debug_filesystems/server-b/var/lib/alias_sync/auto_aliases.db

# === BUILDING ===

# Build the project
build:
    cargo build

# Build in release mode
build-release:
    cargo build --release

# Build with optimizations for native CPU
build-native:
    RUSTFLAGS="-C target-cpu=native" cargo build --release

# Cross-compile for arm64 (Raspberry Pi 4)
build-arm64:
    cargo build --release --target aarch64-unknown-linux-musl

# Build .deb package for arm64 (also builds host inject_deb_scripts)
deb-arm64: build-arm64 build-release
    cargo deb --no-build --target aarch64-unknown-linux-musl
    ./target/release/inject_deb_scripts target/debian target/aarch64-unknown-linux-musl/release/maintainer_scripts

# Build .deb package for host architecture.
# cargo-deb cannot handle binary maintainer scripts (it requires UTF-8),
# so we build the .deb first, then inject the compiled maintainer_scripts
# binary as postinst/prerm/postrm into the control archive.
build-deb: build-release
    cargo deb --no-build
    ./target/release/inject_deb_scripts target/debian target/release/maintainer_scripts

# Clean build artifacts
clean:
    cargo clean

# === TESTING ===

# Run all tests
test:
    cargo test --workspace

# Run tests with output
test-verbose:
    cargo test --workspace -- --nocapture

# Run tests with specific pattern
test-pattern PATTERN:
    cargo test --workspace {{PATTERN}}

# Run tests and watch for changes
test-watch:
    cargo watch -x test

# Run tests with coverage (requires cargo-tarpaulin)
coverage:
    cargo tarpaulin --workspace --out Html

# Run property-based tests only (if using proptest)
test-prop:
    cargo test prop

# Run integration tests only
test-integration:
    cargo test --test '*'

# Build release and run .deb packaging pipeline test
test-deb: build-release
    cargo test --test binary_integration full_deb_build_pipeline -- --nocapture

# Install and purge the .deb via dpkg --root (requires fakeroot)
test-dpkg: build-deb
    cargo test --test binary_integration dpkg_install_and_purge -- --nocapture

# Run dual-daemon .deb lifecycle test
test-dual: build-deb
    cargo test --test binary_integration dual_daemon_deb_lifecycle -- --nocapture --ignored --exact

# Run dual-daemon arm64 .deb lifecycle test (requires qemu-user-static)
test-dual-arm64: deb-arm64
    cargo test --test binary_integration arm64_dual_daemon_deb_lifecycle -- --nocapture --ignored

# Run benchmarks
bench:
    cargo bench

# === CODE QUALITY ===

# Format code
fmt:
    cargo fmt

# Check formatting without making changes
fmt-check:
    cargo fmt --check

# Run clippy linter (all targets including tests)
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Run clippy on release profile (catches dead-code warnings that differ between profiles)
lint-release:
    cargo clippy --workspace --all-targets --release -- -D warnings

# Quick check without building
check:
    cargo check --workspace

# Check all targets and features
check-all:
    cargo check --workspace --all-targets --all-features

# Fix automatically fixable lints
fix:
    cargo fix --allow-dirty

# === DOCUMENTATION ===

# Generate and open documentation
doc:
    cargo doc --open

# Generate documentation for all dependencies
doc-all:
    cargo doc --all --open

# Check documentation for errors
doc-check:
    cargo doc --workspace --no-deps

# === DEPENDENCIES ===

# Update dependencies
update:
    cargo update

# Audit dependencies for security vulnerabilities
audit:
    cargo audit

# Check for outdated dependencies
outdated:
    cargo outdated

# Add a new dependency
add CRATE:
    cargo add {{CRATE}}

# Add a development dependency
add-dev CRATE:
    cargo add --dev {{CRATE}}

# Remove a dependency
remove CRATE:
    cargo remove {{CRATE}}

# === UTILITY ===

# Show project tree structure
tree:
    tree -I 'target|node_modules'

# Show git status
status:
    git status

# Create a new module
new-module NAME:
    mkdir -p src/{{NAME}}
    echo "//! {{NAME}} module" > src/{{NAME}}/mod.rs
    echo "pub mod {{NAME}};" >> src/lib.rs

# Create a new integration test
new-test NAME:
    echo "//! Integration test for {{NAME}}" > tests/{{NAME}}.rs

# Create a new example
new-example NAME:
    echo "//! Example: {{NAME}}" > examples/{{NAME}}.rs

# === CI/CD SIMULATION ===

# Run all CI checks locally
ci: fmt-check lint lint-release build-deb test test-deb test-dpkg test-dual doc-check
    @echo "All CI checks passed!"

# Pre-commit hook simulation
pre-commit: fmt lint test
    @echo "Pre-commit checks passed!"

# Full development cycle check
full-check: clean build test lint doc audit
    @echo "Full development cycle completed successfully!"

# === INSTALLATION ===

# Install development tools
install-tools:
    rustup component add rustfmt clippy
    cargo install cargo-watch cargo-tarpaulin cargo-audit cargo-outdated

# Install additional development tools
install-extras:
    cargo install cargo-expand cargo-machete cargo-deny cargo-udeps

# Install git hooks
install-hooks:
    #!/usr/bin/env bash
    echo "Installing git hooks..."
    for hook in git-hooks/*; do
        if [ -f "$hook" ]; then
            hook_name=$(basename "$hook")
            cp "$hook" ".git/hooks/$hook_name"
            chmod +x ".git/hooks/$hook_name"
            echo "  ✓ Installed $hook_name"
        fi
    done
    echo "Git hooks installed successfully!"

# === TEMPLATE SETUP ===

# Initialize a new project from this template
init PROJECT_NAME:
    #!/usr/bin/env bash
    if [ -f Cargo.toml ]; then
        echo "Cargo.toml already exists. Skipping initialization."
    else
        echo "Initializing new Rust project: {{PROJECT_NAME}}"
        cargo init --name {{PROJECT_NAME}}
        mkdir -p src/modules tests examples benches docs
        echo "pub mod modules;" > src/lib.rs
        echo "Project initialized! Edit Cargo.toml to customize dependencies."
    fi

# Clean up template for new project
cleanup-template:
    rm -rf .git
    git init
    @echo "Template cleaned up. Ready for your new project!"

# === RELEASE ===

# Prepare for release (dry run)
release-check:
    cargo publish --dry-run

# Create a new release (requires manual version bump)
release:
    cargo publish

# === ADVANCED ===

# Profile the application
profile:
    cargo build --release
    perf record --call-graph=dwarf ./target/release/$(basename $(pwd))
    perf report

# Expand macros for debugging
expand:
    cargo expand

# Find unused dependencies
unused-deps:
    cargo machete

# Security-focused dependency check
security-check:
    cargo deny check

# Find duplicate dependencies
duplicate-deps:
    cargo tree --duplicates

# === HELP ===

# Show detailed help for cargo commands
help:
    @echo "Cargo commands reference:"
    @echo "  cargo run      - Run the project"
    @echo "  cargo test     - Run tests"
    @echo "  cargo build    - Build the project"
    @echo "  cargo fmt      - Format code"
    @echo "  cargo clippy   - Run linter"
    @echo "  cargo check    - Quick syntax check"
    @echo "  cargo doc      - Generate documentation"
    @echo ""
    @echo "Use 'just <command>' for convenience aliases!"