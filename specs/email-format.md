# E-mail Format for Alias Creation

## Overview

Aliases are created by sending a simple e-mail to a special address.
The format is intentionally minimal so it can be composed on a phone
in seconds.


## Format

- **To**: `makeaddress@<domain>`. The local part is a compile-time
  constant (see configuration.md). The domain is whichever domain
  the user sends to; the program extracts it from `--recipient`
  for use in the confirmation e-mail.
- **From**: The authenticated user. The local username (the part
  before `@`) becomes the alias target (the right-hand side of the
  alias line).
- **Subject**: The alias name (becomes the left-hand side of the
  alias line)
- **Body**: First line is the description/comment stored in the
  metadata. Additional lines beyond the first are an error.

The sender must be authenticated via SASL (see
email-authentication.md). Unauthenticated submissions are rejected.


## Example

Creating alias `kent-carrental` for user `kent`:

```
To: makeaddress@one-domain.com
From: kent@one-domain.com
Subject: kent-carrental

Rental car at the airport
```

Results in the alias file entry:

```
# 2026-02-05 — Rental car at the airport
kent-carrental: kent
```


## Strict Parsing

The body must contain at most one line of text (ignoring trailing
blank lines/whitespace). If the body contains additional content, the
request is rejected with an error. This prevents silent
misprocessing -- for example, if a future `multiaddress` command with
extra target lines is accidentally sent to `makeaddress`.


## Confirmation

On success (both servers committed), the originating server sends a
confirmation e-mail:

- **To**: The new alias on the domain that received the request (e.g.,
  If `kent@one-domain.com` sent the mail then
  `kent-carrental@one-domain.com` gets the confirmation). This tests
  that the alias works end-to-end.
- **From**: `postmaster`.
- **Subject**: "New E-mail Alias Created"
- **Content**: Brief confirmation that the alias was created, with
  the description. The user gets a concrete address to copy and paste.

Note: The alias will also work on other domains served by the same
servers (e.g., `kent-carrental@other-legit-domain.org`), but the
confirmation is sent to the domain that received the original request.

Only the originating server sends a confirmation. The other server
does not.


## Errors

On failure, an error reply is sent:

- **To**: The sender's address (the authenticated user).
- **From**: `postmaster`.
- **Subject**: "Error Creating E-mail Alias"
- **Content**: What went wrong (alias already exists, other server
  unreachable, etc.), and how to use the facility correctly, and copy
  of the original e-mail that prompted the error (truncated if
  necessary).


## Sending Mechanism

The program sends outbound e-mail (confirmations and error replies)
by piping a composed message to `/usr/sbin/sendmail -t`, which
Postfix provides. The `-t` flag tells sendmail to extract
recipients from the message headers. This avoids opening an SMTP
connection and lets Postfix handle queuing, DKIM, and delivery.

Note: For the `pipe` subcommand, there is an alternative for
errors. Postfix generates its own bounce when the pipe exits with
a permanent failure code, and includes the program's stderr in
the diagnostic. This may be sufficient for simple error cases,
avoiding the need to compose and send a separate error e-mail.
When richer error content is needed (e.g., usage instructions),
the program sends its own reply via sendmail and exits 0 so
Postfix does not also bounce.


## Future Verbs

Other operations will use separate special addresses rather than
overloading `makeaddress` with a command language. For example:

- `deleteaddress` -- remove an alias
- `listaddresses` -- query existing aliases
- `multiaddress` -- create an alias with multiple targets

Each address defines its own expected format. This approach keeps each
operation simple and strictly validated.
