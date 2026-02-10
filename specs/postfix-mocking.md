This is a placeholder.

This document needs to be written and cover the following ways we
depend on Postfix:

- Receive e-mail messages requesting a new alias be created.
  This includes SASL authentication data (`${sasl_username}`,
  `${sasl_method}`) passed as command-line arguments via the pipe
  transport -- this is our authentication mechanism.
- Deliver e-mail replies (success confirmations and error reports),
  both via `/usr/sbin/sendmail -t`.
- Query what other aliases exist across all of Postfix's alias
  files, via `postconf alias_maps` then reading those files.
- Run `postalias` when we have created a new alias.

For each of these, can we reasonably simulate what Postfix does?

We would want to do this for integration tests, to test `.deb`
installation, to run in debug mode. (Anything else?)
