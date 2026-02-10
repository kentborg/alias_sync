This is a placeholder.

This document needs to be written and cover the following ways we
depend on Postfix:

- Receive e-mail messages requesting a new alias be created.
- Deliver e-mail success replies that it was created.
- Deliver e-mail error replies that it failed.
- Tell us what other alias exist.
- Run `postalias` when we have crated a new alias.

Did I mess any? If so, add them to the list.

For each of these, can we reasonably simulate what Postfix does?

We would want to do this for integration tests, to test `.deb`
installation, to run in debug mode. (Anything else?)
