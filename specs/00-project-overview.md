# Project Design and Rationale

## Background

I run my own personal e-mail, on two geographically separated servers,
supporting multiple internet domains, running Postfix and
Dovecot. These two servers are symmetrical. When things are running
correctly, both are live to send and receive e-mail, they use the
Dovecot sync feature to keep the mailboxes synchronized. Users can
talk to one or the other. The purpose of this design is if one is
offline the other is still operational.


## Project Purpose

Because I control my own domains, I can have custom e-mail aliases as
I please.

This project is software to make it easy for my (very few) users to
create new aliases, on-the-fly, and have them synchronized between the
two servers.

The project is written in Rust. This is also my first Claude Code
project.


## Overview

This document is a top-level requirements specification. It is
supported by these other documents:

- `application.md`

  How we use our generic communications and syncing protocols.

  We have carefully abstracted our communications and syncing to be as
  clean and generic as possible, which means they make no mention of
  our specific problem space. This describes how they apply to this
  problem.

- `alias-file-format.md`

  Conventions for formatting and storing our metadata in the alias
  file format.

- `communications.md`

  Protocol used for communication between the two e-mail servers.

- `sync.md`

  Protocol used for synchronizing aliases between the two e-mail
  servers.

- `email-format.md`

  Users create new aliases via a specially formatted e-mail, this
  document defines that simple format.

- `email-authentication.md`

  How the special e-mails are verified to be legitimate.

- `cli.md`

  Defines the command line interface.

- `mtls-certificates.md`

  We do mutual TLS authentication, using pinned self-signed
  certificates.

- `configuration.md`

  Describes parameters that can be defined by the user and those that
  are compile time constants.

- `runtime-config.md`

  Describes how runtime configuration works, specifically running in a
  debug mode on a development machine vs. running on two production
  servers thousands of miles apart.

- `deb-packaging.md`

  We install via a Debian `.deb` package, for both production *and*
  debugging. Installation is a difficult thing to design and
  particularly to test.

- `logging.md`

  How we do logging.
  
  
- `mock-commands.md`

  We want testing and debugging environments to be as close to
  production as possible. A mock commands binary provides fake
  versions of Postfix tools and system commands so that both the
  `.deb` maintainer scripts and the Rust program run their full
  code paths during debug installs and testing.

- `testing.md`

  Testing strategy: unit tests, integration tests (single and
  two-instance), and installation tests. Describes what we test
  at each layer, the test infrastructure (mock command log
  parsing, mail spool inspection), and what can only be verified
  in production.


## Program Name

Note that the program was not presumed, rather like all constants is
defined in one place, the `Cargo.toml` file. This might make looking
at other files a bit odd.


## Limitation

Though the two servers are redundant and expected to be able to
operate independently, this feature (at least initially) only works
when both servers are up and running and can communicate with each
other.


## Mechanisms

New aliases are created by two means:

- An e-mail sent to a special address, with a specific format
  requesting a new alias be created.
  
- A CLI command.


## Security

This process takes security *very* seriously, security is core to this
process. This effort is based not on a deranged "move fast and break
things" policy.

This program has two external points of attack that need to be secure:

- The request e-mail.

  This is secured by only processing e-mails that originate via SASL
  e-mail, by slightly constraining what a request e-mail can do (only
  direct the alias to the originating user), and by declaring that we
  trust our users. This is a private e-mail server with only a few
  users who are all essentially family, deciding to trust them is
  outside the security boundaries of this project.
  
- Communications between the two servers.

  Requests are made on one server which then coordinates with the
  other over a network connection. This is secured via self-signed,
  mutual TLS certificates. 

In addition to this expansion of our external attack surface, any
software is at risk of internal implementation and business logic
errors.

We are mitigating this in the following ways:

- We are programming in Rust (even key parts of the installation are
  written in Rust). 
  
  There are whole classes of errors that cannot exist in programs the
  Rust compiler is willing to compile. These can be generalized as
  "memory safety" problems, and they are the prime source of security
  vulnerabilities in real systems. We are avoiding them from the
  start.
  
  Further, beyond memory safety, Rust insists upon extensive
  consistency and thoroughness across the whole program and its
  dependencies. This should improve the quality of our business logic
  and its implementation. This improves our security.
  
  
- Choosing dependencies carefully.

  For example, we are using `rustls` instead of a Rust wrapper around
  OpenSSL. This avoids all the memory safety problems that are certain
  to exist in the C sources of that package.
  
  
- Designing carefully.

  A popular meme these days is "move left", in the sense of doing
  things earlier in the development process. But not everything can
  happen first, *some* things must be deferred, but no one ever
  mentions "move right".
  
  In our case we are doing design first (moving it to the left) and
  deferring implementation (moving it to the right) until design and
  plans for implementation are complete.
  
  This design also has an emphasis on simplicity and not including
  features that might be convenient but increase the attack
  surface. For example, TLS has become big and complex, and in that
  complexity can bring security vulnerabilities. We are using TLS in a
  very constrained way.


- Designing carefully, part two.

  This program was created in collaboration with Claude Code, circa
  version 4.6, in early 2026. Claude wrote all the code.
  
  Note that this is *not* "vibe coding"; a human with long software
  experience designed this program, and was firmly in charge of its
  implementation.

  We are using extensive and careful specifications. This made it
  possible for Claude to have clear instructions while implementing,
  but Claude was also key in writing the specifications, in checking
  against another, from different perspectives, from different Claude
  contexts (instances), in response to different input from the human.
  
  Claude is by no means perfect, but the human saw Claude point out
  real problems and inconsistencies while working on the specs. This
  LLM was clearly adding rigor to the process.
  
  More rogor is more reliable and better security.


- Declared an ambitious and possibly silly goal.

  We have the ambition for this program to be complete, to work, and
  to work correctly, the very first time it is run. We have the ambition
  to have it install correctly the very first time it is installed.
  
  We are giving ourselves the chance (and requirement) to run this in
  an offline, debug mode before deploying in production, but that
  debug mode also has the same ambition for correctness, running
  correctly the first time, including having an install procedure that
  is as close to production as possible.
  
  This is a decidedly non-standard requirement, particularly for a
  non-trivial program. We are being very careful in our design and
  implementation.
  
  This is not specifically a security goal, but rather a correctness
  goal. And correctness helps security.
  

## Postfix Integration

This program depends on Postfix both as a mechanism for knowing to
create new aliases (the special e-mail), and as the customer of these
aliases.


### Aliases

Postfix installations have a default `/etc/aliases` file for
aliases. We consider this a file that is outside our control and we
will not be touching this file. Instead we will have our own aliases
file, in a directory that we create. That will be in the aliases
format but will also follow additional conventions to make it suitable
for automated editing. This file should not be edited manually except
with care, by someone who is aware of this program and its
requirements.


### E-mail Triggered Alias Creation

Users create new aliases via special e-mail messages, and we
configure Postfix to run our program on receiving messages sent to that
address. Further, we have Postfix passing to our program SASL details
of the e-mail so we can only honor authenticated e-mails sent by our
users.


### E-mail Replies

We also use Postfix to reply to the user to report errors or to send a
test message to the new alias to confirm the alias's successful
creation.


## Single Executable

There is a single executable. It is run as a daemon to implement the
server, it is invoked by Postfix when a special alias creating e-mail
arrives, and it is run manually by the administrator to use the CLI.

There are other Rust binaries that help in testing and in
installation.
