# Stage A Findings: Pre-Phase-3 Spec Consistency Check

Date: 2026-02-12

Five haiku agents reviewed Phase 3 specs against each other and against
the already-built code. Findings below, grouped by severity.

## Clean Areas (no action needed)

**alias-file crate**: Spec and code are tightly aligned. Metadata format,
normalization rules, validation, round-trip properties, and edge cases all
verified. No contradictions or ambiguities found.

**postfix integration**: Spec and code agree on paths, commands, file
formats, and configuration parameters. Two minor documentation gaps noted
below but nothing that affects correctness.

## HIGH — Application Spec Gaps

These are architectural decisions that affect the entire daemon. If the spec
doesn't nail them down, the implementing session will guess, and guesses
about threading and error recovery cause subtle bugs.

### H1. Daemon thread model unspecified

The application spec describes what the daemon does but not how it's
structured. Missing:
- Which threads run the listener, recovery, and cert watching?
- What is the startup sequence?
- How do threads communicate (channels, shared state, etc.)?

Relevant spec: application.md, lines ~307-338 (daemon monitoring section).

### H2. Signal handling missing

No SIGTERM, SIGINT, or SIGHUP behavior is specified. The daemon needs:
- Graceful shutdown on SIGTERM/SIGINT (finish in-flight operations, close
  listener, exit)
- Possibly SIGHUP for config/cert reload (or rely on file polling only?)

Relevant spec: application.md (not mentioned anywhere).

### H3. Retry state machine incomplete

The spec says retry intervals double on failure, capped at 5 minutes. But:
- When the peer is unreachable during an e-mail-triggered sync, does the
  pipe process block waiting for recovery, or fail immediately with an
  exit code? (The Postfix pipe timeout is relevant here.)
- Is retry interval state lost on daemon restart?
- Which constants in constants.rs correspond to "normal timeout interval"?

Relevant spec: application.md lines ~329-339.

### H4. Conflict detection flow unclear

The spec says "check postconf alias_maps" before adding an alias, but:
- Is this done inside the prepare callback (under the sync protocol's
  exclusive lock) or before calling initiate()?
- On conflict, how does the error reach the user? For pipe: which exit
  code? For CLI: stderr message?
- Does the prepare callback call into the postfix module, or does the
  application layer do the check before invoking sync?

Relevant spec: application.md lines ~248-280.

## MEDIUM — Certificate Spec Gaps

### M1. Polling constants missing from constants.rs

The cert spec specifies 5s degraded / 30s healthy polling intervals, but
these constants are not defined in the constants module. They need to be
added before cert_watch is implemented.

Relevant: mtls-certificates.md lines ~227-237, constants.rs.

### M2. Application spec doesn't mention cert_watch

The cert spec describes certificate monitoring in detail, but application.md
never references cert_watch — not in startup, not in the thread model, not
anywhere. The application spec needs to describe when and how cert_watch
is started and how it interacts with the daemon lifecycle.

Relevant: mtls-certificates.md lines ~218-268, application.md.

### M3. Key-cert pair validation method unspecified

The cert spec says to validate that key and cert match on reload, but
doesn't describe how (sign/verify? key ID comparison?). The communications
crate's CertMaterial::from_pem() parses them independently without checking
they match.

Relevant: mtls-certificates.md lines ~241-254, communications/src/tls.rs.

## MEDIUM — Email Spec Ambiguities

### M4. "First line" of e-mail body undefined for MIME

The email-format spec says the body must contain "at most one line of text"
but doesn't address:
- Multipart MIME messages (text/plain part only? reject multipart?)
- Line ending semantics (CRLF per SMTP vs. LF)
- What "ignoring trailing blank lines" means precisely

Relevant: email-format.md lines ~49-54.

### M5. Sender identity source implicit

email-format.md says "the authenticated user" becomes the alias target but
doesn't explicitly state this comes from --sasl-user (the Postfix macro),
not the From: header. email-authentication.md is clear about this, but the
two specs should be self-consistent so an implementer reading only one
doesn't get confused.

Relevant: email-format.md line ~16, email-authentication.md line ~100.

### M6. Em-dash escaping responsibility unclear

alias-file-format.md requires converting ` — ` to ` - ` in descriptions.
email-format.md doesn't mention this. Which module is responsible?
- email_format (during parsing, before returning the description)?
- application (when assembling the alias entry)?
- alias-file (during serialization)?

The alias-file crate already does it during serialization, but email_format
could also do it, leading to double-conversion confusion.

Relevant: alias-file-format.md lines ~68-72, email-format.md.

## LOW — Documentation Gaps

### L1. delgroup not mentioned in mock-commands.md prose

The mock_commands binary implements a delgroup handler, and installation.rs
calls it during postrm_purge, but the mock-commands spec's prose listing
of system dependencies omits it. (The SBIN_COMMANDS array in the spec does
include it.)

### L2. postalias vs. postmap distinction unexplained

The mock treats them identically, but they serve different Postfix purposes
(postalias for alias databases, postmap for other lookup tables). The spec
should note this so an implementer doesn't accidentally swap them.

### L3. peer.crt permissions not set during installation

installation.rs sets chmod 600 on server.key and chmod 644 on server.crt,
but doesn't explicitly set permissions on peer.crt. Filesystem defaults
are probably fine (644), but the spec should be explicit.

## Status

- [x] H1-H4: Spec amendments applied to application.md (session 19)
- [x] M1: Constants added to constants.rs (session 19)
- [x] M2-M6: Spec clarifications applied (session 19)
- [ ] L1-L3: Fix during implementation or whenever convenient
