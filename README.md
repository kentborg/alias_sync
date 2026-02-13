# alias_sync

Synchronize e-mail aliases across a pair of geographically separated
Postfix mail servers.

## What This Is

A single Rust binary that runs as a daemon, a Postfix pipe transport,
and a CLI tool. Users create new e-mail aliases by sending a specially
formatted message to a designated address. The program validates the
request (SASL authentication, format checks), coordinates with the
peer server over mutual TLS so both create the alias atomically, and
sends a confirmation e-mail back through the new alias to prove it
works on both servers.

The two servers communicate using self-signed, pinned mTLS
certificates that the program generates and manages itself. No
certificate authority, no OpenSSL.

## Why It Exists

The author runs personal e-mail on two redundant Postfix/Dovecot
servers, physically located about 3,000 miles apart. Creating aliases
by hand on both machines was tedious and error-prone. This program
automates it.

This is a personal tool solving a personal problem. Very few people
run their own mail servers, and fewer still run redundant pairs. It is
published not because others are expected to use it, but because the
way it was built is interesting.

## How It Was Built

All code in this repository was written by Claude (Anthropic's
Opus 4.5, Opus 4.6, Sonnet 4.5, and Haiku 4.5 models) using Claude Code. The
human designed the system, wrote detailed specifications, directed
implementation, and reviewed everything, but did not write code. This
was the human's first experience with Claude Code, chosen as a
learning project.

The collaboration produced 16 specification documents before
implementation began. Claude was instrumental in both writing and
cross-checking these specs, catching inconsistencies from different
perspectives across different contexts.

This is decidedly *not* vibe coding. A human with long software
experience was firmly in charge of design and made all architectural
decisions.

### The Stunt

The explicit goal is for this program to be complete and correct the
first time it runs against reality -- not just passing tests in
synthetic environments, but actually working on the first real
install and first real execution. This includes:

- First `dpkg -i` on the development machine installs correctly
- First debug-mode run works end-to-end
- First cross-compiled deploy to two production Raspberry Pi 4
  servers, 3,000 miles apart, works

This is an unusual ambition for a non-trivial program (~15,000 lines
of Rust across 4 workspace crates). Whether it succeeds remains to
be seen.

## Architecture

A Cargo workspace with four crates:

- **sync-protocol** -- Generic transaction-based sync protocol with
  crash recovery. Makes no mention of aliases or e-mail.
- **alias-file** -- Parses, writes, and fingerprints Postfix alias
  files. Handles metadata stored in adjacent comment lines.
- **communications** -- mTLS transport layer using rustls.
- **alias_sync** (binary crate) -- Wires the libraries together.
  CLI, Postfix integration, daemon loop, certificate management.

Additional binary targets:

- **maintainer_scripts** -- dpkg postinst/prerm/postrm as compiled
  Rust, not shell scripts. Dispatches on `argv[0]`.
- **mock_commands** -- Fake Postfix tools and system commands for
  testing and debug installs.
- **inject_deb_scripts** -- Inserts the compiled maintainer scripts
  into the `.deb` package after cargo-deb runs.

### Unusual Design Choices

**Maintainer scripts are Rust binaries.** dpkg requires only that
they be executable. The project's philosophy is to minimize shell
scripting to near zero.

**The `.deb` package is a first-class development artifact,** built
early and exercised continuously, not bolted on at the end.
Installation correctness is treated with the same rigor as runtime
correctness.

**No async runtime.** Blocking I/O with threads. The workload is
tiny (a handful of aliases per year) and simplicity matters more
than throughput.

## Testing

293 tests across unit, integration, and installation layers:

- Library crate unit tests (pure logic, no I/O)
- Integration tests that spawn the real binary with mock commands
- Two-instance tests with real mTLS on localhost
- Installation tests using `fakeroot dpkg --root` against the built
  `.deb`

```bash
just ci    # fmt-check, lint, lint-release, test, test-deb,
           # test-dpkg, test-dual, doc-check (~45s)
```

## Project Status

Feature-complete. All tests passing. Awaiting first real-world run.

## License

MIT

---

This README was written by Claude (Opus 4.6). All code in this
repository was also written by Claude.
