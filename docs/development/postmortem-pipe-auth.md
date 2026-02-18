# Post-Mortem: Pipe Auth Check Rejected All Authenticated Users

## Version

1.0.3


## Symptom

After a clean installation (no mail outage this time), sending an
e-mail to `makeaddress@borg.org` produced a bounce:

    <makeaddress@borg.org>: permission denied. Command output: SASL user
        'kentborg' not authorized to create aliases for 'makeaddress@borg.org'

The pipe transport was working -- Postfix successfully delivered
the message to alias_sync. But the program rejected it.


## Root Cause

The `validate_pipe_auth` function compared the SASL login name
against the full recipient address:

```rust
if !sasl_user.eq_ignore_ascii_case(destination) {
    return Err(AuthError::DestinationMismatch { ... });
}
```

Postfix passes the SASL username as a bare login name (e.g.
`kentborg`), and the recipient is the full address (e.g.
`makeaddress@borg.org`). These can never match. Every authenticated
user was rejected.

The check was designed as if the SASL username and the recipient
should be the same person -- a model that makes no sense for this
application. The `makeaddress@` address is a shared alias-creation
endpoint. Any authenticated user on the system should be allowed
to create aliases by sending mail to it.


## Why Testing Missed It

The unit tests for `validate_pipe_auth` passed full e-mail addresses
for both `sasl_user` and `destination`:

```rust
assert!(validate_pipe_auth("kent@example.com", "kent@example.com").is_ok());
```

This tested the comparison logic correctly but used values that
don't reflect what Postfix actually passes. In production, Postfix
passes the bare SASL login name (from the SASL authentication
exchange), not a full e-mail address.

The integration tests (`test-dual`) exercise the pipe subcommand
with mock data but used matching values, so they didn't expose the
mismatch either.

The bug was in the design, not the implementation. The code did
exactly what it was written to do -- the spec was wrong.


## Fix

Removed the `DestinationMismatch` variant and the destination
comparison entirely. The auth check now only verifies that
`sasl_user` is non-empty (i.e. the submission was authenticated).
Any authenticated user may create aliases.


## Lessons

- Test with realistic values. SASL usernames from Postfix are bare
  login names, not full e-mail addresses. Tests using
  `kent@example.com` for both parameters masked the real-world
  mismatch.

- Question the security model during design. "Does the sender's
  identity need to match the recipient?" is a design question, not
  an implementation question. For a shared alias-creation address,
  the answer is obviously no.

- This was the first runtime bug (all previous failures were
  installation/packaging problems). The program had never
  successfully processed a message before this attempt.
