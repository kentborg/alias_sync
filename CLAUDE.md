# Claude Code Generation Guidelines for Rust Projects

## Project Overview

This is my first Claude Code project, I might need more help than
usual.

The project will be written in Rust.

### Background

I run my own personal e-mail, on two servers, running Postfix and
Dovecot, geographically separated for reduncancy. Both are live to
send and receive e-mail, and I use the Dovecot sync feature to keep
the mailboxes synchronized.

Note: At some point I intent to replace Dovecot with another IMAP
server, I don't want to do anything that will lock me into Dovecot. (I
don't this is likely to be a problem, but I want to make sure.

### Project

Because I control my own domains, I can have custom e-mail aliases as
I please. 

This project is software to make it easy for my (very few) users to
create new aliases, on-the-fly.

### Mechanisms

At lease initially this will be by sending a specially formatted
e-mail to a special e-mail address. This special e-mail can be sent to
either server.

That special address is aliased to run a program that interpretes and
validates the e-mail, and creates a new alias locally. This software
also creates a matching alias on the other server, synchronizing the
aliases between the two servers.

Successfully adding an alias will be confirmed by sending an e-mail to
that new alias. An attempt to add an alias can fail, in which case an
error e-mail is sent to the user.

### Synchronization

Because a server might be offline when a new alias is created, the
other server needs to be synchronized once it is again reachable.
Because my portion of the internet might be partitioned, with both
servers staying alive but not able to reach each other, the
synchronization needs to be able to handle split-brain changes made to
both sides.

The limited nature of the kinds of changes possible in this system
should make synchronization easier. Maybe the only possible conflict
is two users trying to claim the same global alias, in that case a
temporary resolution might be to direct e-mail sent to that alias to
all of the users trying to use it, while also complaining to some
human to manually fix it. The users of these servers are essentiall
all family, the security risk of sending e-mail too broadly is
limited.

### Security

Initially security for creating aliases will be weak, mostly through
obscutity, but not nonexistent:

 - The format won't be public. (Obscurity.)
 - The operation will be limited to creating a new alias. Previous
   aliases can't be hijacked.
 - The e-mail will need to come from the user who will be the
   recipient of this alias.

NOTE: It might be possible to secure this e-mail mechanism by
verifying that the special e-mail originated over an SSL connection to
the companion IMAP server.

NOTE: Do not push this to a public repository until insecure e-mail
based alias creation has been replaced with something much more secure.

TODO: Once a more secure mechanism has been created, remove insecure
e-mail based alias creation.

Security for the two servers talking to each other will be much
greater, probably using public keys to establish SSL connections.

### Postfix Integration

The normal location for alias information is `/etc/aliases` (and then
a database built from that via `postalias`). I have an existing file
there, I don't want to interfere with that.

Instead I will be creating a new alias file that will only be used for
this project, and will be used in addition to `/etc/aliases`.

This new file's syntax will be a legitimate alias file, but it will
follow a strict convention to have comment lines adjacent to the alias
lines to provide metainformation, such as a comment, date,
synchronization/merge status, etc. I expect this "comment" will be
serialized to and from Rust, so it can store other information—though
simple data, of limited size, not arbitrary binary data. I want this
to be compact, human readable and editable. I also want it to be
extensible, so new entries with different metadata will be compatible
with previous entries.


## Core Architecture Principles

### 1. Error Handling & Resource Management
- **Use Result types**: Prefer `Result<T, E>` over panics for recoverable errors
- **Explicit error handling**: Use `?` operator and proper error propagation
- **RAII pattern**: Rust's ownership system handles resource cleanup automatically
- **Custom error types**: Create domain-specific error types using `thiserror` or `anyhow`

```rust
// Good example
use anyhow::{Context, Result};

fn process_file(path: &str) -> Result<String> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read file: {}", path))?;
    
    // Process content...
    Ok(content)
}
```

### 2. Concurrency & Thread Safety
- **Ownership model**: Leverage Rust's ownership system for thread safety
- **Async/await**: Use `tokio` for asynchronous programming
- **Channel communication**: Use `mpsc` channels for thread communication
- **Mutex/RwLock**: Use for shared mutable state when necessary

```rust
// Async example
use tokio::time::{sleep, Duration};

async fn fetch_data(url: &str) -> Result<String> {
    let response = reqwest::get(url).await?;
    let text = response.text().await?;
    Ok(text)
}
```

### 3. Configuration & Dependency Injection
- **Serde configuration**: Use `serde` for serialization/deserialization
- **Environment variables**: Use `dotenvy` for environment configuration
- **Dependency injection**: Pass dependencies explicitly through constructors
- **Feature flags**: Use Cargo features for conditional compilation

## File and Directory Structure

### Standard Layout
```
rust-project/
├── src/                    # Source code
│   ├── main.rs            # Binary entry point
│   ├── lib.rs             # Library entry point
│   ├── bin/               # Additional binary targets
│   ├── modules/           # Application modules
│   │   ├── mod.rs
│   │   ├── config.rs
│   │   └── utils.rs
│   └── tests/             # Integration tests
├── tests/                 # Additional integration tests
├── benches/               # Benchmarks
├── examples/              # Usage examples
├── docs/                  # Documentation
├── assets/                # Static assets
├── target/                # Build artifacts (gitignored)
├── Cargo.toml             # Project manifest
├── Cargo.lock             # Dependency lock file
└── README.md              # Project documentation
```

### File Naming Conventions
- **Rust files**: Use snake_case (e.g., `user_service.rs`, `auth_handler.rs`)
- **Test files**: Integration tests in `tests/` directory
- **Module files**: `mod.rs` for module declarations
- **Binary targets**: Place in `src/bin/` for additional executables

## Code Style & Standards

### Documentation
- **Rustdoc comments**: Use `///` for public API documentation
- **Module documentation**: Document modules with `//!` at the top
- **Examples**: Include code examples in documentation
- **Cargo.toml metadata**: Include proper project metadata

```rust
/// Processes user authentication requests.
///
/// # Arguments
///
/// * `username` - The user's username
/// * `password` - The user's password
///
/// # Returns
///
/// Returns `Ok(User)` if authentication succeeds, or `Err(AuthError)` if it fails.
///
/// # Examples
///
/// ```
/// let user = authenticate("alice", "secret123")?;
/// println!("Welcome, {}!", user.name);
/// ```
pub fn authenticate(username: &str, password: &str) -> Result<User, AuthError> {
    // Implementation...
}
```

### Logging Standards
- **Structured logging**: Use `tracing` for structured logging
- **Log levels**: Use appropriate levels (trace, debug, info, warn, error)
- **Contextual logging**: Include relevant context with spans
- **Performance**: Use logging guards for expensive operations

```rust
use tracing::{info, debug, error, instrument};

#[instrument]
async fn process_request(request_id: u64) -> Result<Response> {
    debug!("Processing request {}", request_id);
    
    match handle_request(request_id).await {
        Ok(response) => {
            info!("Request {} processed successfully", request_id);
            Ok(response)
        }
        Err(e) => {
            error!("Failed to process request {}: {}", request_id, e);
            Err(e)
        }
    }
}
```

### Testing Requirements
- **Unit tests**: Include `#[cfg(test)]` modules in source files
- **Integration tests**: Place in `tests/` directory
- **Property testing**: Use `proptest` for property-based testing
- **Mocking**: Use `mockall` for mocking dependencies
- **Coverage**: Use `cargo tarpaulin` for code coverage

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_basic_functionality() {
        let result = process_data("test input");
        assert!(result.is_ok());
    }

    proptest! {
        #[test]
        fn test_property_based(input in ".*") {
            let result = validate_input(&input);
            prop_assert!(result.is_ok() || result.is_err());
        }
    }
}
```

## Platform-Specific Considerations

### Cross-Platform Compatibility
- **Conditional compilation**: Use `cfg` attributes for platform-specific code
- **Path handling**: Use `std::path::Path` for cross-platform path operations
- **Feature detection**: Use `cfg!` macro for runtime feature detection

```rust
#[cfg(target_os = "windows")]
fn platform_specific_function() {
    // Windows-specific implementation
}

#[cfg(unix)]
fn platform_specific_function() {
    // Unix-specific implementation
}
```

## Common Patterns & Anti-Patterns

### Do's
- ✅ Use `Result<T, E>` for error handling
- ✅ Leverage ownership and borrowing for memory safety
- ✅ Use iterators instead of manual loops
- ✅ Implement `Display` and `Debug` traits appropriately
- ✅ Use `clippy` for code quality checks
- ✅ Write comprehensive tests and documentation
- ✅ Use `serde` for serialization needs
- ✅ Follow Rust naming conventions

### Don'ts
- ❌ Don't use `unwrap()` in production code
- ❌ Don't use `panic!` for normal error flow
- ❌ Don't ignore compiler warnings
- ❌ Don't use `unsafe` without careful consideration
- ❌ Don't create unnecessary allocations
- ❌ Don't write untested code
- ❌ Don't use global mutable state

## Development Workflow

### Feature Development
1. **Design API**: Define public interfaces and types first
2. **Write tests**: Write failing tests before implementation
3. **Implement incrementally**: Build in small, testable increments
4. **Document thoroughly**: Include examples and edge cases
5. **Commit atomically**: Make small, focused commits

### Code Review Checklist
- [ ] Follows Rust idioms and conventions
- [ ] Proper error handling with `Result` types
- [ ] Comprehensive test coverage
- [ ] Clear documentation and examples
- [ ] No compiler warnings or clippy lints
- [ ] Appropriate use of lifetimes and borrowing
- [ ] Performance considerations addressed
- [ ] Security best practices followed

## Performance Considerations

### Memory Management
- **Zero-cost abstractions**: Leverage Rust's zero-cost abstractions
- **Avoid unnecessary allocations**: Use string slices over owned strings when possible
- **Iterator chains**: Use iterator adaptors for efficient data processing
- **Profiling**: Use `perf` and `flamegraph` for performance analysis

### Async Performance
- **Async runtime**: Choose appropriate async runtime (tokio, async-std)
- **Concurrent operations**: Use `join!` and `select!` for concurrency
- **Buffering**: Use appropriate buffer sizes for I/O operations
- **Connection pooling**: Implement connection pooling for database/network operations

## Security & Privacy

### Data Handling
- **Input validation**: Validate all external inputs
- **Sanitization**: Sanitize data before processing
- **Secure defaults**: Use secure defaults for configurations
- **Secrets management**: Never hardcode secrets in source code

### Memory Safety
- **Ownership system**: Rust's ownership prevents many security issues
- **Bounds checking**: Array bounds are checked at runtime
- **Type safety**: Use strong typing to prevent logic errors
- **Unsafe code**: Minimize and carefully review any `unsafe` blocks

## Tooling & Development Environment

### Essential Tools
- **Rustfmt**: Code formatting with `cargo fmt`
- **Clippy**: Linting with `cargo clippy`
- **Cargo**: Build system and package manager
- **Rust analyzer**: IDE integration for better development experience

### Code Search & Analysis
- **Ripgrep**: Fast text search with `rg`
  - `rg "pattern"` for basic search
  - `rg -t rust "pattern"` to search only Rust files
  - `rg -A 5 -B 5 "pattern"` for context lines
- **IDE integration**: Configure your editor for Rust development

### Testing Tools
- **Cargo test**: Built-in test runner
- **Tarpaulin**: Code coverage analysis
- **Criterion**: Benchmarking framework
- **Proptest**: Property-based testing

## Common Dependencies

### Core Libraries
- **serde**: Serialization/deserialization
- **tokio**: Async runtime
- **anyhow/thiserror**: Error handling
- **tracing**: Structured logging
- **clap**: Command-line argument parsing

### Testing Libraries
- **proptest**: Property-based testing
- **mockall**: Mocking framework
- **criterion**: Benchmarking
- **tempfile**: Temporary file handling in tests

## Example Prompts for Claude

### Implementing New Features
```
Implement a REST API client for the GitHub API using reqwest and serde. 
Include proper error handling, rate limiting, and comprehensive tests. 
Add documentation with examples and integrate with the existing project structure.
```

### Fixing Issues
```
Fix the lifetime issue in the parser module where the returned references 
don't live long enough. The compiler error is in src/parser.rs:42. 
Ensure proper lifetime annotations and consider using owned types where necessary.
```

### Refactoring
```
Refactor the database module to use async/await pattern with tokio. 
Convert the blocking database calls to async versions and update 
all callers accordingly. Maintain backward compatibility where possible.
```

### Performance Optimization
```
Optimize the image processing pipeline for better performance. 
Profile the current implementation and identify bottlenecks. 
Consider using SIMD operations or parallel processing with rayon.
```

---

This guidance ensures Claude generates idiomatic, safe, and performant Rust code that follows community best practices and modern Rust development patterns.
