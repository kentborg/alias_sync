# Rust Claude Code Starter Template

A comprehensive starter template for Rust projects optimized for development with Claude Code. This template provides a solid foundation with best practices, tooling configurations, and development guidelines for building robust Rust applications.

## 📁 Project Structure

```
my-rust-project/
├── src/                   # Source code
│   ├── main.rs            # Binary entry point
│   ├── lib.rs             # Library entry point
│   └── modules/           # Application modules
├── tests/                 # Integration tests
├── benches/               # Benchmarks
├── examples/              # Usage examples
├── docs/                  # Documentation
├── .gitignore             # Git ignore rules
├── CLAUDE.md              # Claude Code guidelines
├── Cargo.toml             # Project manifest
├── specs/                 # Specifications
└── README.md              # This file
```

## 🛠️ Development Workflow

### Running the project
```bash
# Build and run
cargo run

# Run tests
cargo test

# Run with all features
cargo run --all-features
```

### Code Quality
```bash
# Format code
cargo fmt

# Run linter
cargo clippy -- -D warnings

# Check without building
cargo check

# Run security audit
cargo audit
```

### Testing
```bash
# Run all tests
cargo test

# Run tests with output
cargo test -- --nocapture

# Run specific test
cargo test test_name

# Generate code coverage
cargo tarpaulin --out Html
```

## 🤖 Claude Code Integration

This template includes a comprehensive `CLAUDE.md` file that provides:

- **Architecture guidelines**: Error handling, concurrency patterns, and configuration management
- **Code style standards**: Documentation, logging, and testing requirements
- **Development patterns**: Best practices and anti-patterns specific to Rust
- **Example prompts**: How to effectively communicate with Claude for various tasks

### Key Features for Claude Development

1. **Structured Error Handling**
   - Uses `Result<T, E>` types consistently
   - Includes examples with `anyhow` and `thiserror`

2. **Async/Await Support**
   - Pre-configured for `tokio` runtime
   - Examples for concurrent operations

3. **Comprehensive Testing**
   - Unit test templates
   - Property-based testing with `proptest`
   - Integration test structure

4. **Documentation Standards**
   - Rustdoc comment templates
   - Example-driven documentation

## 🚀 Building for Production

```bash
# Build release version
cargo build --release

# Run release version
cargo run --release

# Create optimized binary
RUSTFLAGS="-C target-cpu=native" cargo build --release
```

## 📚 Learning Resources

- [The Rust Programming Language Book](https://doc.rust-lang.org/book/)
- [Rust by Example](https://doc.rust-lang.org/rust-by-example/)
- [Async Programming in Rust](https://rust-lang.github.io/async-book/)
- [The Rustonomicon](https://doc.rust-lang.org/nomicon/)

---

## 🎯 Next Steps

3. **Review `CLAUDE.md`** for development guidelines

5. **Start building** your Rust application!

Happy coding with Rust and Claude! 🦀🤖
