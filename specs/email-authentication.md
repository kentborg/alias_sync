# E-mail Authentication for Alias Creation

## Problem

Users create aliases by sending specially formatted e-mails to a
special address. We need to ensure that only authenticated local users
can trigger alias creation, and that external attackers cannot forge
requests.


## Mechanism: Postfix Pipe Macros

When Postfix delivers mail via a pipe transport (as used for our
alias-triggering address), it can pass internal queue metadata as
command-line arguments to the invoked program. This metadata includes
SASL authentication information from the SMTP session that submitted
the message.

The key macros:

- `${sasl_username}` -- The authenticated username. Empty string if
  the message was not authenticated (e.g., arrived via port 25 from an
  external server).
- `${sasl_method}` -- The SASL mechanism used (e.g., "PLAIN",
  "LOGIN"). Empty string if unauthenticated.

These values come from Postfix's internal queue metadata, not from
message headers. They cannot be forged by manipulating the e-mail
content or headers. An external attacker connecting to port 25 without
authenticating will always produce empty strings.


## Trust Model

The trust chain is:

1. The user's mail client connects to the server via SMTPS (port 465,
   implicit TLS) or submission (port 587, STARTTLS).
2. The user authenticates via SASL (username and password over the
   encrypted connection).
3. Postfix records the SASL authentication result in its internal
   queue metadata.
4. When Postfix pipes the message to our program, it expands
   `${sasl_username}` from that metadata.
5. Our program receives the username as a command-line argument.

An external attacker sending mail via port 25:
- Does not authenticate via SASL.
- Postfix expands `${sasl_username}` to an empty string.
- Our program sees an empty username and rejects the request.

An external attacker cannot forge the SASL metadata because:
- It is set by the local Postfix instance based on the actual SMTP
  session state.
- It is stored in the queue file, not in message headers.
- The program is invoked by Postfix itself, not by the sender.


## Postfix Configuration

In `master.cf`, define a pipe transport for the alias handler:

```
alias_handler  unix  -  n  n  -  -  pipe
    flags=F user=alias_sync
    argv=/usr/local/sbin/alias_sync pipe
    --sasl-user ${sasl_username}
    --sender ${sender}
    --recipient ${recipient}
```

The special alias address (in `/etc/aliases` or equivalent) routes to
this transport.

Notes:
- `user=alias_sync` -- the Unix user the program runs as (TBD, see
  project-overview.md on special user).
- `flags=F` -- prepend a "From " line (standard for pipe delivery).
- `${sender}` -- the envelope sender, useful for logging and for
  verifying the sender matches the authenticated user.
- `${recipient}` -- the envelope recipient (the special alias
  address).


## Program Behavior

When invoked, alias_sync checks the following before processing:

1. **Authentication present**: `--sasl-user` must be non-empty. If
   empty, reject immediately -- the message was not submitted by an
   authenticated user.
   
   TODO: What about backscatter spam? If we bounce a message to port
   25 we could be originating spam from a forged sender. Is there a
   way to reject these e-mail during the connection? So there can
   still be a bounce, but making the legit originating sesrver
   generate the bounce to its own legit user.

2. **User is authorized**: The SASL username must be in the list of
   users permitted to create aliases. Initially this could be a simple
   list in the config file.

3. **Sender consistency**: The envelope sender (`--sender`) should
   correspond to the authenticated user. This prevents an
   authenticated user from impersonating another user. (Postfix can
   also enforce this via `reject_sender_login_mismatch`, but
   defense-in-depth is good.)

   TODO: We can't use `reject_sender_login_mismatch` because users
   need to be able to send e-mail "from" one of these aliases. Please
   update the above accordingly.

4. **Alias recipient matches user**: The new alias being created
   should deliver to the authenticated user, not to someone else. A
   user should only be able to create aliases for themselves.

If any check fails, the program exits with a non-zero status. Postfix
will then generate a bounce or defer the message depending on the exit
code.


## Interaction with Dual-Server Architecture

The e-mail can arrive at either server. The authentication check
happens on whichever server receives the e-mail -- both servers run
Postfix with SASL authentication on their submission ports. Once
authenticated and validated, the alias creation proceeds via the
normal sync protocol (see sync-protocol.md).

Both servers must have the same e-mail users.


## What This Replaces

This replaces the "security through obscurity" approach described in
project-overview.md, where the e-mail format was kept non-public as the
primary defense. With SASL authentication:

- The e-mail format can be public knowledge without security risk.
- Only authenticated users on the mail system can trigger alias
  creation.
- Each request is tied to a specific authenticated identity.

The mTLS requirement for server-to-server communication (see
sync-protocol.md) is a separate security layer and is unchanged.

TODO: Update this and the project-overview.md. I think it is still
worth mentioning that this is not "security through
obscurity". (True?)


## Limitations

- Requires that submission ports (465/587) are configured with SASL
  authentication, which is standard practice.
- SASL usernames and alias recipients are both Linux usernames on
  the server, so the authorization check is a straightforward string
  comparison. If the SASL setup ever changed to use a different
  namespace (e.g., e-mail addresses), a mapping would be needed.
- This only authenticates the submission. It does not encrypt or sign
  the e-mail content. Content integrity is not a concern here because
  the program is invoked directly by the local Postfix instance with
  the message as delivered.

TODO: Does this interact with the fact that this server does not have
isolated domains? That is, there are multiple domains but only one set
of users, each of which will receive mail no matter which domain it
was sent to.


## Alternative Considered: Received Header Inspection

Postfix can include SASL authentication info in the topmost Received
header (via `smtpd_sasl_authenticated_header = yes`), showing
`(Authenticated sender: username)` and using the `ESMTPSA` protocol
keyword. The topmost Received header is added by the local Postfix
instance and cannot be forged by external senders.

This was rejected in favor of pipe macros because:
- Pipe macros are simpler (command-line argument vs. header parsing).
- Pipe macros cannot be confused with forged lower Received headers.
- Pipe macros come from queue metadata, a cleaner trust boundary.

The Received header approach remains available as a secondary signal
if needed.


## References

- **Postfix pipe(8) man page** --
  [[https://www.postfix.org/pipe.8.html]] or `man pipe`
  Documents `${sasl_username}`, `${sasl_method}`, `${sasl_sender}`,
  and other macro expansions available in the `argv=` command line.
  This is the primary mechanism we depend on.

- **Postfix postconf(5) man page** --
  [[https://www.postfix.org/postconf.5.html[[ or 
  Documents `smtpd_sasl_authenticated_header` (the alternative
  Received header approach) and other SASL-related parameters.

- **Postfix SASL README** --
  [[https://www.postfix.org/SASL_README.html]]
  Overview of SASL authentication in Postfix, covering both the
  submission side (our users authenticating) and the server side.

- **RFC 4954 -- SMTP Service Extension for Authentication** --
  [[https://www.rfc-editor.org/rfc/rfc4954]]
  Defines the SMTP AUTH extension that SASL authentication uses.

- **RFC 3848 -- ESMTP and LMTP Transmission Types Registration** --
  [[https://www.rfc-editor.org/rfc/rfc3848]]
  Defines the `ESMTPA`, `ESMTPS`, and `ESMTPSA` keywords used in
  Received headers to indicate authentication and TLS status.

- **RFC 8314 -- Cleartext Considered Obsolete** --
  [[https://www.rfc-editor.org/rfc/rfc8314]]
  Re-assigns port 465 for implicit TLS submission (`submissions`),
  which is what our users use.
