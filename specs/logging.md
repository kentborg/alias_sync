# Logging Specification

## Overview

Logging uses the `log` crate (the standard Rust logging facade) with
the `syslog` crate as the backend. All log messages go to syslog
using the `mail` facility, so they end up in the same log file as
Postfix messages. This is intentional: the program is part of the
mail infrastructure and its logs belong with the rest of the mail
logs.


## Backend Choice

**`syslog` via the `mail` facility**, not `env_logger` or file-based
logging.

Rationale:
- This is a mail system daemon, not a web service. Syslog with the
  mail facility is the standard approach for mail infrastructure on
  Linux.
- Postfix already logs to syslog via the mail facility. Our logs
  appear alongside Postfix's in the same file (typically
  `/var/log/mail.log`), giving a unified view of mail operations.
- When invoked by Postfix via `pipe(8)`, stderr is already captured
  by Postfix and logged via syslog. Using syslog directly is
  consistent with this.
- Log file management (rotation, retention) is handled by the
  existing syslog and logrotate infrastructure. No new log files to
  manage.

The `log` facade is stable and backend-agnostic. If the backend
needs to change later, only the initialization code changes; all
`info!()`, `warn!()`, `error!()` calls throughout the codebase
remain unchanged.


## Initialization

At startup, before any other work:

```rust
let syslog_tag = match cli.base_path.file_name().and_then(|n| n.to_str()) {
    Some(name) => format!("{}/{}", env!("CARGO_PKG_NAME"), name),
    None => env!("CARGO_PKG_NAME").to_string(),
};
syslog::init(
    syslog::Facility::LOG_MAIL,
    log::LevelFilter::Info,
    Some(&syslog_tag),
)
```

The syslog tag includes the last component of `--base-path` when
present (e.g., `alias_sync/server-a`), so two debug instances are
distinguishable in the shared log file. In production with
`--base-path /`, the tag is just `alias_sync`.

### Per-Mode Considerations

- **Daemon mode**: Logs to syslog. This is the primary mode.
- **Postfix pipe mode**: Logs to syslog. Short-lived process,
  typically just a few log messages per invocation.
- **CLI mode**: Logs to syslog. Also writes to stderr with
  sufficient detail for the user to understand what went wrong.


## Log Levels

| Level | Usage                                                       |
|-------|-------------------------------------------------------------|
| error | Irrecoverable failures: can't reach peer, hash mismatch,    |
|       | corrupt files. Things that need admin attention.            |
| warn  | Recoverable problems: retrying a connection, stale PID file |
|       | found, transaction collision ("try again").                 |
| info  | Normal operations: alias created, sync completed, daemon    |
|       | started/stopped. The default level.                         |
| debug | Detailed operational info: transaction IDs, hash values,    |
|       | file contents being sent. For troubleshooting.              |
| trace | Not used initially. Reserved for very verbose diagnostics.  |

The default level is `info`, but can be overridden in the config
file. Log level can be changed in a running system by changing the
config setting and restarting of the daemon.


## Message Content

Log messages should include enough context to be useful in a shared
log file alongside Postfix messages:

- Transaction IDs when available
- Alias names being created
- Peer server address for sync operations
- Error details (not just "failed")

Avoid logging sensitive information. Alias names and descriptions
are not considered sensitive (they appear in the alias file which is
world-readable by Postfix).


## Open Questions

- Mechanism for changing log level (CLI flag like `--verbose`,
  `--debug`, or a runtime signal).
- Log message format details (syslog handles timestamps and
  facility; what else do we include in the message body?).
