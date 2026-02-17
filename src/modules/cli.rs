//! Clap subcommand definitions and argument parsing.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

/// Alias synchronization for dual Postfix servers.
#[derive(Parser)]
#[command(author, version, about)]
pub struct Cli {
    /// Base path for all file and directory locations (default: /)
    // env value must match constants::BASE_PATH_ENV
    #[arg(short = 'b', long, default_value = "/", env = "ALIAS_SYNC_BASE_PATH")]
    pub base_path: PathBuf,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Handle incoming alias-creation e-mail (invoked by Postfix pipe transport).
    Pipe {
        /// SASL-authenticated username from Postfix. Empty string if unauthenticated.
        #[arg(long)]
        sasl_user: String,

        /// Envelope sender address.
        #[arg(long)]
        sender: String,

        /// Envelope recipient address (the special alias-creation address).
        #[arg(long)]
        recipient: String,
    },

    /// Create an alias from the command line.
    NewAlias {
        /// The alias name (left-hand side).
        alias: String,

        /// The delivery target (right-hand side). Comma-separated for multiple.
        destination: String,

        /// Description stored in the metadata comment. Multiple words joined.
        description: Vec<String>,
    },

    /// Run as the listening server for inbound sync requests.
    Daemon,

    /// Initialize directories, certificates, and configuration.
    Setup {
        /// TCP port for the sync server.
        #[arg(long)]
        listen_port: Option<u16>,

        /// host:port of the other server.
        #[arg(long)]
        peer_address: Option<String>,
    },

    /// Check configuration, certificates, peer connectivity, and consistency.
    Status,

    /// Configure Postfix for alias_sync (transport, alias_maps, etc.).
    ConfigurePostfix,
}
