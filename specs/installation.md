TODO: Possibly package this program as a `.deb`, have scripts that
install and uninstall. (How testable are `.debs`?) If we do this the
rest of the "TODO"s in this file become obsolete. If we do a `.deb`,
might the installation create the certificates, and tell the admin to
copy the public certificates between the two machines? If there is
further configuration needed trigger that with a `dpkg-reconfigure`?


TODO: These instructions assume the binary is built on each e-mail
server. More likely it is built on a third machine, `scp`ed by a
normal user to each machine, and then configured on each machine. And
the configuration from a `sudo bash` session so `sudo` doesn't need to
be repeated constantly. Please update to reflect this. Distinguish
commands performed by root vs a non-root user by including a prompt in
the string. For example `root@server-a:/etc# ` vs `user@server-a:~$ `.


# Installation

## Overview

Steps to install alias_sync on a pair of mail servers. Both
servers are configured identically except for the config file
(which has different peer addresses) and the mTLS certificates
(which are unique to each server).

Perform all steps on both servers unless noted otherwise.


## On the Binary Name

The name of the binary comes from the Cargo.toml file and is subject
to that value changing. In this file we assume the name is
`alias_sync` to make it readable. This will need to be changed if the
name changes, or in any automated implementation of this procedure
refer probably code that name once.


## Prerequisites

- Postfix running and handling mail for the relevant domains
- SASL authentication configured on submission ports (465/587)
  (see email-authentication.md)
- Rust toolchain (for building) or a pre-built binary
- `openssl` CLI (for certificate generation)


## 1. Build the Binary

On a build machine (or each server):

```
cargo build --release
```

Install:

```
sudo cp target/release/alias_sync /usr/local/sbin/
sudo chmod 755 /usr/local/sbin/alias_sync
```


## 2. Create Service User and Group

```
sudo groupadd alias_sync
sudo useradd -r -s /usr/sbin/nologin -g alias_sync alias_sync
```

TODO: Double check the man pages for `groupadd`, `useradd`, and
`usermod` to be certain these commands are correct. Claude can get
these wrong from memory, my user once lost the ability to run `sudo`
because Claude gave me a command that inadvertently removed me from
the `sudo` group. If that happened on a remote server that would be
*very* bad.

Add any human users who should be able to run CLI commands
(e.g., `new-alias`) to the group:

```
sudo usermod -aG alias_sync kentborg
```

Authorization for CLI usage is based on membership in this group.


## 3. Create Directories

```
sudo mkdir -p /etc/alias_sync
sudo mkdir -p /var/lib/alias_sync
sudo mkdir -p /var/run/alias_sync
```

Permissions:

```
sudo chown alias_sync:alias_sync /etc/alias_sync
sudo chmod 750 /etc/alias_sync

sudo chown alias_sync:alias_sync /var/lib/alias_sync
sudo chmod 755 /var/lib/alias_sync

sudo chown alias_sync:alias_sync /var/run/alias_sync
sudo chmod 755 /var/run/alias_sync
```

`/etc/alias_sync` is 750 because it will contain the private key.
`/var/lib/alias_sync` is 755; its contents (alias file, transaction
files) are not sensitive.


## 4. Generate and Exchange mTLS Certificates

See `mtls-certificates.md` for full details.

On server A:

```
cd /etc/alias_sync
sudo -u alias_sync openssl req -x509 \
  -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 \
  -keyout server.key -out server.crt \
  -days 3650 -nodes \
  -subj "/CN=alias-sync-server-a"
sudo chmod 600 server.key
sudo chmod 644 server.crt
```

On server B, same with `-subj "/CN=alias-sync-server-b"`.

TODO: Is `alias-sync-server-a` (and`-b`) a final value or an example
to be changed to a final value? If so, make that clear, and say what
format that name takes.

Exchange public certificates:

```
# From server A, copy its cert to server B:
scp /etc/alias_sync/server.crt serverB:/etc/alias_sync/peer.crt

# From server B, copy its cert to server A:
scp /etc/alias_sync/server.crt serverA:/etc/alias_sync/peer.crt
```

Set ownership on the copied files:

```
sudo chown alias_sync:alias_sync /etc/alias_sync/peer.crt
sudo chmod 644 /etc/alias_sync/peer.crt
```


## 5. Write Config File

Create `/etc/alias_sync/config.toml` on each server.

Server A:

```toml
listen_port = 8001
peer_address = "server-b.example.com:8001"
```

Server B:

```toml
listen_port = 8001
peer_address = "server-a.example.com:8001"
```

See `configuration.md` for details. Port numbers and addresses
will vary per deployment.

```
sudo chown alias_sync:alias_sync /etc/alias_sync/config.toml
sudo chmod 640 /etc/alias_sync/config.toml
```


## 6. Create the Alias File

Create an empty alias file and build its database:

```
sudo touch /var/lib/alias_sync/auto_aliases
sudo chown alias_sync:alias_sync /var/lib/alias_sync/auto_aliases
sudo chmod 644 /var/lib/alias_sync/auto_aliases
sudo postalias /var/lib/alias_sync/auto_aliases
```


## 7. Postfix Configuration

Three changes to Postfix configuration.


### 7a. Add the Alias File to Postfix

In `/etc/postfix/main.cf`, add the new alias file to
`alias_maps` and `alias_database`:

```
alias_maps = hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases
alias_database = hash:/etc/aliases, hash:/var/lib/alias_sync/auto_aliases
```

If these settings already have values, append the new file to the
existing list.


### 7b. Define the Pipe Transport

In `/etc/postfix/master.cf`, add:

```
alias_handler  unix  -  n  n  -  -  pipe
    flags=F user=alias_sync
    argv=/usr/local/sbin/alias_sync pipe
    --sasl-user ${sasl_username}
    --sender ${sender}
    --recipient ${recipient}
```
TODO: Double check the above against postfix documentation.


See `email-authentication.md` for the meaning of each macro.


### 7c. Route the Special Address

In `/etc/postfix/main.cf`, ensure a transport map is configured:

```
transport_maps = hash:/etc/postfix/transport
```

If `transport_maps` already has a value, add the new file to the
list.

In `/etc/postfix/transport`, add a line for each domain served:

```
makeaddress@one-domain.com    alias_handler:
makeaddress@other-domain.org  alias_handler:
```

TODO: Is there a way to do this without exhaustively listing domains?
If not, how to make sure any newly added or removed domains are
reflected?


Build the transport map and reload Postfix:

```
sudo postmap /etc/postfix/transport
sudo postfix reload
```


## 8. systemd Unit File

Create `/etc/systemd/system/alias_sync.service`:

```ini
[Unit]
Description=Alias Sync Daemon
After=network.target postfix.service

[Service]
Type=simple
ExecStart=/usr/local/sbin/alias_sync daemon
User=alias_sync
Group=alias_sync
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
```

Enable and start:

```
sudo systemctl daemon-reload
sudo systemctl enable alias_sync
sudo systemctl start alias_sync
```


## 9. Verify

### Check the daemon is running

```
sudo systemctl status alias_sync
```

### Check certificate setup

The daemon logs a startup message and any certificate warnings
to syslog (mail facility). Check `/var/log/mail.log`.


### Test peer connectivity

TODO: A `status` or `ping` subcommand would be useful here.
For now, check the daemon logs on both servers after both are
started.


### Test alias creation via CLI

```
alias_sync new-alias test-install kent Test installation alias
```

Verify it appears in the alias file on both servers:

```
grep test-install /var/lib/alias_sync/auto_aliases
```

Then clean it up by manually editing the file on both servers
(no delete command yet).


### Test alias creation via e-mail

Send a test e-mail:

```
To: makeaddress@one-domain.com
From: kent@one-domain.com
Subject: test-email-install

Test e-mail installation alias
```

Check that the alias appears on both servers and that a
confirmation e-mail arrives.


## Firewall

Both servers need to accept inbound TCP connections on the
configured listen port (e.g., 8001) from the other server. If
a firewall is in place, add a rule for this.

TODO: This needs to be moved to earlier in this file.


## Uninstallation

1. `sudo systemctl stop alias_sync && sudo systemctl disable alias_sync`
2. Remove the `alias_handler` transport from master.cf
3. Remove the transport_maps entries
4. Remove the alias file from `alias_maps` and `alias_database`
   in main.cf
5. `sudo postfix reload`
6. Remove files: `/usr/local/sbin/alias_sync`,
   `/etc/alias_sync/`, `/var/lib/alias_sync/`,
   `/etc/systemd/system/alias_sync.service`
7. `sudo userdel alias_sync && sudo groupdel alias_sync`

TODO: Double check that this really undo all of the installation steps.
