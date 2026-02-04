# Project Design and Rationale

## Project Overview

This is my first Claude Code project, I might need more help than
usual.

The project will be written in Rust.


## Program Name

Note that the program is TBD, kind of forever. The name used in the
code comes from the package name in the `Cargo.toml` file. All file
and directory and other names based on this name come from the
`constants` module, never a hard coded string.


## Background

I run my own personal e-mail, on two servers, running Postfix and
Dovecot, geographically separated for redundancy. Both are live to
send and receive e-mail, and I use the Dovecot sync feature to keep
the mailboxes synchronized.

Note: At some point I intend to replace Dovecot with a different IMAP
server, I don't want to do anything that will lock me into Dovecot. (I
don't think this is likely to be a problem, but I want to make sure.)


## Project Purpose

Because I control my own domains, I can have custom e-mail aliases as
I please.

This project is software to make it easy for my (very few) users to
create new aliases, on-the-fly.


## Limitation

Though the two servers are redundant and expected to be able to
operate independently, this feature will (at least initially) only
work when both servers are up and running and can communicate with
each other.


## Mechanisms

At least initially this will be by sending a specially formatted
e-mail to a special e-mail address. This special e-mail can be sent to
either server.

That special address is aliased to run a program that interprets and
validates the e-mail, and creates a new alias locally and communicates
with the other server for it to create the alias. If either fails it
turns into a no-op, and the user will get back an error.


## Security

Initially security for creating aliases will be weak, mostly through
obscurity, but not nonexistent:

 - The format won't be public. (Obscurity.)
 - The operation will be limited to creating a new alias. Previous
   aliases can't be hijacked.
 - The e-mail will need to come from the user who will be the
   recipient of this alias.

NOTE: It might be possible to secure this e-mail mechanism by
verifying that the special e-mail originated over an SSL connection to
the companion IMAP server.

NOTE: Do not push this to any public repository until insecure e-mail
based alias creation has been replaced with something much more
secure.

TODO: Once a more secure mechanism has been created, remove insecure
e-mail based alias creation.

Security for the two servers talking to each other will be much
greater, probably using public keys to establish SSL connections.


## Postfix Integration

The normal location for alias information is `/etc/aliases` (and then
a database built from that via `postalias`). I have an existing file
there, I don't want to interfere with that.

Instead I will be creating a new alias file that will only be used for
this project, and will be used in addition to `/etc/aliases`.

This new file's syntax will be a legitimate alias file, but it will
follow a strict convention to have comment lines adjacent to the alias
lines to provide metainformation, such as a comment, date, etc. I
expect this "comment" will be serialized to and from Rust, so it can
store other information—though simple data, of limited size, not
arbitrary binary data. I want this to be compact, human readable and
editable. I also want it to be extensible, so new entries with
different metadata will be compatible with previous entries.


## Temporary Storage

Temporary but persistent storage for restarting transactions will be
in something like `/var/lib/alias_sync/` (survives a computer crash),
but in code refer to this via `VAR_LIB_DIR`.


## Configuration

Stable configuration will be in something like `/etc/alias_sync/`, including mTLS
keys, but in code refer this via `ETC_DIR`.


## Special User

I would like to create a special user and run as that for most work. I
would like to drop all unnecessary privileges as soon as
possible. 

Whether this happens is TBD.


## Single Executable

There will be a single executable. It will be run as a daemon to
implement the server, it will be invoked by Postfix when a special
alias creating e-mail arrives, it will be run manually by the
administrator to use the CLI.

TBD: Whether this will be a multi-call binary on the example of
Busybox. 

A CLI instance would best live in `/usr/local/sbin`, the Postfix and
daemon instances could also live there, but maybe it would be better
to have them be elsewhere, in which case multi-call determined by the
name of the symbolic link makes sense.


## Daemon Server Instance

Follows standard daemon habits, such as recording its PID in something
like `/var/run/alias_sync_server.pid` (in code refer to this via
`SERVER_PID_PATH`), probably using the crate `pidlock`.


## Non-Daemon Client Instances

Whether invoked by Postfix, a CLI, or some other method, there can be
only one editing instance of this program running on a given server at
any one time, so we also need to use something like `pidlock`, on
something like `/var/run/alias_sync_client.pid`. (Again, in code refer
to this via `CLIENT_PID_PATH`.)
