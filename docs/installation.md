# Installation Guide

This guide covers building the `.deb` package and installing it on
a pair of mail servers.


## Building

### Build Requirements

- Rust toolchain (edition 2024)
- `cargo-deb` (`cargo install cargo-deb`)
- `just` command runner (`cargo install just`)

For cross-compiling to arm64 (e.g., Raspberry Pi):

- `gcc-aarch64-linux-gnu` (apt package, provides the cross-linker)
- `rustup target add aarch64-unknown-linux-musl`

For running the cross-architecture tests on the build machine:

- `qemu-user-static` (apt package)
- `libc6:arm64` (apt package, requires `dpkg --add-architecture arm64`
  and `apt update` first)


### Building the `.deb` Package

For the host architecture:

    just build-deb

For arm64 (cross-compile):

    just deb-arm64

Both produce the `.deb` in `target/debian/`. For example:

    target/debian/alias-sync_1.0.2-1_arm64.deb

The build compiles the main binary, the maintainer scripts binary,
and a tool that injects the compiled maintainer scripts into the
`.deb` control archive (cargo-deb cannot handle binary maintainer
scripts natively).


### Running Tests Before Deploying

    just ci                # full CI suite (~45s)
    just test-dual-arm64   # arm64 two-instance lifecycle test

The `test-dual-arm64` recipe cross-compiles, builds the arm64 `.deb`,
installs it via `fakeroot dpkg --root`, starts two daemons under
qemu-user-static, exchanges certificates, creates and syncs aliases,
and verifies consistency. This exercises the actual production
artifact on the development machine.


## Installing

This section walks through installing on a pair of mail servers.
Both servers are configured identically except for the config file
(which has different peer addresses) and the mTLS certificates
(which are unique to each server).

Perform all steps on both servers unless noted otherwise.


### Prerequisites

- Postfix running and handling mail for the relevant domains
- SASL authentication configured on submission ports (465/587)
- A `.deb` package file (e.g., `alias-sync_1.0.2-1_arm64.deb`)


### Step 1: Choose Port Numbers and Addresses

Before installing anything, decide on a port number for each
server. Both servers can use the same port (typical) or different
ports. You also need the hostname or IP address that each server
will use to reach the other.

Example for two servers with the same port:

| Server   | Listen Port | Peer Address           |
|----------|-------------|------------------------|
| server-a | 8001        | server-b.example:8001  |
| server-b | 8001        | server-a.example:8001  |

Write these down. You will need them during installation.


### Step 2: Open Firewall Ports

Each server must accept inbound TCP connections on its listen port
from the other server. This may require changes in two places:

- **On-host firewall** (ufw, nftables, iptables, etc.)
- **NAT/router** between the servers (port forwarding)

Open the ports now, before installing the package.


#### Testing Port Reachability

Use `nc` (netcat) to verify that traffic can flow in both
directions. On most Debian systems `nc` is already installed
(`netcat-openbsd` package).

On server-a, start a temporary listener:

    nc -l -p 8001

On server-b, test the connection:

    nc -zv server-a.example 8001

A success looks like:

    Connection to server-a.example 8001 port [tcp/*] succeeded!

Then repeat in the other direction (listener on server-b, test
from server-a). If either direction fails, fix the firewall
or router before proceeding.


### Step 3: Install the Package

Copy the `.deb` file to each server and install it with `dpkg`.
The `LISTEN_PORT` and `PEER_ADDRESS` environment variables pass
configuration to the installer.

On server-a:

    sudo env LISTEN_PORT=8001 PEER_ADDRESS=server-b.example:8001 \
        dpkg -i alias-sync_1.0.2-1_arm64.deb

On server-b:

    sudo env LISTEN_PORT=8001 PEER_ADDRESS=server-a.example:8001 \
        dpkg -i alias-sync_1.0.2-1_arm64.deb

(The `env` is needed because `sudo` strips environment variables
by default.)

Replace the port numbers and addresses with your values from
Step 1.


#### What Happens During Installation

The postinst script performs these steps automatically:

1. Creates the `alias_sync` system user and group
2. Creates directories (`/etc/alias_sync/`, `/var/lib/alias_sync/`)
3. Generates a config file from the environment variables
4. Generates a self-signed mTLS certificate (EC P-256, 10 years)
5. Creates an empty alias file and builds its Postfix database
6. Sets file ownership and permissions

It then pauses to walk you through Postfix configuration.
You will be making changes to two Postfix files in another
terminal while the installer waits:

- `/etc/postfix/main.cf` — add the alias file to `alias_maps`
  and `alias_database`; add a `transport_maps` entry
- `/etc/postfix/master.cf` — add a pipe transport definition
  for the alias handler
- `/etc/postfix/transport` — route the special `makeaddress@`
  address to the pipe transport (one line per e-mail domain the
  server handles)

The installer prints the exact values to use, including the
current settings so you can see what to append.

After Postfix configuration, the installer enables and starts
the daemon via systemd. The daemon starts in degraded mode
(no peer certificate yet) and will upgrade automatically once
`peer.crt` is installed.

Finally, the installer prints remaining manual steps and pauses
for you to read them.


### Step 4: Exchange Certificates

Each server generated its own certificate during installation.
Copy each server's public certificate to the other server as
`peer.crt`:

From server-a:

    scp /etc/alias_sync/server.crt server-b:/tmp/peer-a.crt

On server-b:

    sudo cp /tmp/peer-a.crt /etc/alias_sync/peer.crt
    sudo chown alias_sync:alias_sync /etc/alias_sync/peer.crt
    sudo chmod 644 /etc/alias_sync/peer.crt

Repeat in the other direction (server-b's cert to server-a).

The daemon's certificate watcher detects `peer.crt` automatically.
No restart is needed. Within 30 seconds the daemon will transition
from degraded mode to healthy.


### Step 5: Add Users to the Group

Any user who should be able to create aliases via the CLI
(`new-alias` subcommand) needs to be in the `alias_sync` group:

    sudo adduser USERNAME alias_sync

This is not needed for the e-mail path (pipe subcommand), which
is invoked by Postfix as the `alias_sync` user.


### Step 6: Verify

Run the status command on both servers:

    alias_sync status

A successful result confirms:

- Configuration is valid
- Certificates are loaded and not expired
- The peer is reachable (mTLS handshake succeeds)
- Both servers have the same alias file fingerprint

If status reports the peer as unreachable, check the firewall
(Step 2) and certificate exchange (Step 4) first.


### Uninstallation

To remove the package and all its data:

    sudo dpkg --purge alias-sync

The `postrm purge` script removes configuration files, data files,
transaction files, and the `alias_sync` user and group. It also
prints guidance for cleaning up Postfix configuration manually
(removing alias file references, transport entries, and the pipe
transport from `master.cf`).

Remember to also:

- Close the firewall port opened in Step 2
- Remove `peer.crt` from the other server (if desired)
