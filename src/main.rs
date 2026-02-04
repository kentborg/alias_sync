use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

use alias_sync::modules::config::Config;

#[derive(Parser)]
#[command(author, version, about)]
struct Cli {
    /// Base path for all file and directory locations (default: /)
    #[arg(short = 'b', long, default_value = "/")]
    base_path: PathBuf,

    /// Initialize directory structure and create template config
    #[arg(long)]
    init: bool,

    /// Listen port (used with --init to create config)
    #[arg(long, default_value = "8001")] // REVIEW: If there already is a config file, does this override the value there?
    listen_port: u16, // REVIEW: Is this correct? Isn't there a more specific type?

    /// Peer server address (used with --init to create config)
    #[arg(long, default_value = "localhost:8002")] // REVIEW: If there already is a config file, does this override the value there?
    peer_address: String, // REVIEW: Is this correct? Isn't there a more specific data type?
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    // Debug build safety: require explicit --base-path
    #[cfg(debug_assertions)]
    if cli.base_path == std::path::Path::new("/") {
        eprintln!("Error: Debug build requires explicit --base-path.");
        eprintln!("Use --base-path ./test-data-a for development."); // REVIEW: I think this help string is wrong.
        eprintln!("For production, use a release build.");
        std::process::exit(1);
    }

    // Handle --init: create directory structure, config file, and exit
    if cli.init {
        Config::init_directories(&cli.base_path)?;
        let created = Config::create_config_if_missing(
            &cli.base_path,
            cli.listen_port,
            &cli.peer_address,
        )?;
        println!("Initialized directory structure under {}", cli.base_path.display());
        if created {
            println!("Created config.toml with listen_port={}, peer_address={}",
                     cli.listen_port, cli.peer_address);
        } else {
            println!("Config file already exists, not overwritten.");
        }
        return Ok(());
    }

    // Load configuration
    let config = Config::load(&cli.base_path)?;

    // Validate all paths
    if let Err(errors) = config.validate() {
        eprintln!("Configuration validation failed:");
        for error in &errors {
            eprintln!("  - {}", error);
        }
        eprintln!();
        eprintln!("Run with --init to create missing directories.");
        std::process::exit(1);
    }

    // Normal operation
    println!("Configuration loaded successfully.");
    println!("  Listen port: {}", config.listen_port);
    println!("  Peer address: {}", config.peer_address);
    println!("  Config dir: {}", config.config_dir().display());
    println!("  Var/lib dir: {}", config.var_lib_dir().display());

    // TODO: Start server/client based on mode

    Ok(())
}
