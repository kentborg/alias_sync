# Post-Mortem: Missing transport.db Broke All Mail Delivery

## Version

1.0.2


## Symptom

After installing alias-sync on a production Raspberry Pi, all e-mail
delivery stopped. Internal mail was deferred (not bounced). Mail to
the `makeaddress@` alias-creation address was also deferred. After
the admin manually backed out the Postfix configuration changes,
deferred mail was delivered, but the test message to makeaddress@
bounced: `unknown user: "makeaddress"`.

From `/var/log/mail.log`:

    postfix/trivial-rewrite: warning: hash:/etc/postfix/transport is unavailable.
        open database /etc/postfix/transport.db: No such file or directory
    postfix/trivial-rewrite: warning: hash:/etc/postfix/transport
        lookup error for "kentborg@borg.org"
    postfix/trivial-rewrite: warning: transport_maps lookup failure
    postfix/error: to=<makeaddress@borg.org>, relay=none, delay=0.44,
        dsn=4.3.0, status=deferred (address resolver failure)


## Root Cause

The postinst told Postfix to use a transport table that didn't exist.

The installer's `postfix_install_guidance()` function printed
instructions for the admin to run, including:

    sudo postconf "transport_maps = hash:/etc/postfix/transport"

This told Postfix to consult `/etc/postfix/transport.db` for every
message's routing decision. But the installer never created the
transport file. It printed example entries with a placeholder domain
and told the admin to edit the file manually:

    5. Add to /etc/postfix/transport (one line per domain):

       makeaddress@your-domain.com    alias_handler:

The admin had multiple domains, attempted the substitution, and the
file was either never created or not created correctly. When the
admin pressed Enter, the installer ran:

```rust
run_cmd_allow_failure("postmap", &["/etc/postfix/transport"]);
run_cmd_allow_failure("postfix", &["reload"]);
```

`postmap` failed (no source file to compile), but
`run_cmd_allow_failure` silently ignored the error. Then `postfix
reload` activated the `transport_maps` setting, pointing Postfix at
a nonexistent `.db` file.

Postfix's `trivial-rewrite` daemon performs transport table lookups
for every message, not just messages matching entries in the table.
When the table is unavailable, all mail is deferred with "address
resolver failure" -- a total outage.


## The Chain of Failures

1. The installer told the admin to run `postconf transport_maps = ...`
   but never created the file that setting points to.

2. The guidance used a placeholder domain (`your-domain.com`)
   requiring manual substitution, but the admin had multiple domains,
   making substitution error-prone.

3. `run_cmd_allow_failure("postmap", ...)` silently swallowed the
   failure when postmap couldn't find the source file.

4. `postfix reload` then activated a configuration pointing to a
   nonexistent lookup table, breaking all mail.

5. The `makeaddress` bounce ("unknown user") was a secondary effect:
   with transport lookups failing, Postfix couldn't route to the
   `alias_handler` pipe transport, so it tried local delivery and
   found no Unix user named "makeaddress".


## Why Testing Missed It

The Postfix configuration guidance is printed text -- the installer
gives instructions, the admin executes them. No test exercises the
admin's side of this interaction. The dpkg install tests
(`dpkg_install_and_purge`, `test-dual`) use mock commands, so
`postconf`, `postmap`, and `postfix` are stubs that always succeed.
The test verifies that the installer calls the right commands, not
that the resulting Postfix configuration is valid.

There was no test for the scenario: "what happens when `transport_maps`
is set but the transport file doesn't exist?"

The deeper issue is that there was nothing to test. The critical
step -- creating a correctly formatted transport file -- was
delegated to the admin. The installer had no domain-parsing logic,
no file-generation logic, and no error-handling logic for postmap
failure. You can't test code that doesn't exist.

Rewriting Postfix's configuration validation in the test suite would
be fragile and wrong. But once the installer owns the transport file
(the planned fix), several things become testable:

- **Domain parsing**: given `mydestination = borg.org, other.org,
  localhost, mail.borg.org`, extract the real domains and skip
  hostnames and localhost. Pure logic, no Postfix needed.

- **Transport file generation**: given a list of domains, produce
  correctly formatted entries. The format is simple but the test
  locks it down.

- **Error handling sequencing**: if postmap fails, the installer
  must not proceed to `postfix reload`. The mock postmap can be
  made to fail and the test verifies reload is never called. This
  is the exact failure pattern that caused the outage.

- **File-exists preconditions**: after writing the transport file,
  verify it exists before calling postmap.

The testing gap was not "we don't simulate Postfix well enough" --
it was "we had no logic to test because we delegated the critical
step to a human and silently ignored failure."


## Fix (Planned)

The installer should create the transport file itself rather than
asking the admin to do it. Specifically:

1. Query `postconf -h mydestination` to get the server's domains.
2. Filter out non-domain entries (`localhost`, bare hostnames).
3. Generate transport entries: `makeaddress@<domain>  alias_handler:`
   for each real domain.
4. Write them to `/etc/postfix/transport` (appending, with marker
   comments for later removal on purge).
5. Run `postmap /etc/postfix/transport` and check for failure (not
   `run_cmd_allow_failure`).

The installer has all the information needed to write a correct
transport file. Asking the admin to manually substitute placeholder
domains in a file whose syntax errors cause a total mail outage was
an unnecessary risk.

Additionally, the installer should present a complete Postfix
configuration report showing exactly what will be changed, and let
the admin review before applying. A separate command
will apply the changes, rather than embedding them in the postinst
flow where errors are hard to recover from.


## Lessons

- Never tell Postfix to look for a file you didn't create. Setting
  `transport_maps` without ensuring the `.db` exists is a total mail
  outage waiting to happen.

- `run_cmd_allow_failure` is dangerous when the failure means a
  prerequisite is missing. Silent failure before `postfix reload`
  turned a missing file into an activated broken configuration.

- Placeholder domains in installation guidance are error-prone,
  especially when the admin has multiple domains. If the program can
  query the information from Postfix itself, it should.

- Postfix's `transport_maps` is system-wide. A lookup failure
  doesn't just affect the entries in the table -- it defers all
  mail. This makes the transport file a critical system file that
  the installer should own, not delegate to manual editing.
