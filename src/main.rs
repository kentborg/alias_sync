use anyhow::Result;
use clap::Parser;

use alias_sync::modules::application;
use alias_sync::modules::cli::{Cli, Command};
use alias_sync::modules::configure_postfix;
#[cfg(debug_assertions)]
use alias_sync::modules::constants::{DEBUG_BASE_PATH_A, DEBUG_BASE_PATH_B};
use alias_sync::modules::installation;
use alias_sync::modules::runtime_config::Config;

fn main() -> Result<()> {
    let cli = Cli::parse();

    // Initialize syslog logging (mail facility, like Postfix).
    // Include last component of base_path in the tag so that
    // two debug instances (e.g., server-a, server-b) are
    // distinguishable in the shared log file.
    let syslog_tag = match cli.base_path.file_name().and_then(|n| n.to_str()) {
        Some(name) => format!("{}/{}", env!("CARGO_PKG_NAME"), name),
        None => env!("CARGO_PKG_NAME").to_string(),
    };
    if let Err(e) = syslog::init(
        syslog::Facility::LOG_MAIL,
        log::LevelFilter::Info,
        Some(&syslog_tag),
    ) {
        eprintln!("Failed to initialize syslog: {}", e);
        std::process::exit(1);
    }

    // Debug build safety: require explicit --base-path
    #[cfg(debug_assertions)]
    if cli.base_path == std::path::Path::new("/") {
        eprintln!("Error: Debug build requires explicit --base-path.");
        eprintln!("Use --base-path {} for development.", DEBUG_BASE_PATH_A);
        eprintln!(
            "Or  --base-path {} for the second instance.",
            DEBUG_BASE_PATH_B
        );
        eprintln!("For production, use a release build.");
        std::process::exit(1);
    }

    // Prepend {base_path}/usr/sbin and {base_path}/usr/bin to PATH
    // so that external commands resolve correctly (mocks in debug,
    // real commands in production where base_path is /).
    installation::prepend_base_path_to_path(&cli.base_path);

    // Export BASE_PATH_ENV so child processes (postalias, etc.)
    // inherit the base path when running under mock commands.
    // SAFETY: Called early in main() before spawning threads.
    unsafe {
        std::env::set_var(
            alias_sync::modules::constants::BASE_PATH_ENV,
            cli.base_path.as_os_str(),
        );
    }

    // Setup and configure-postfix run before the config file exists.
    if let Command::Setup {
        listen_port,
        peer_address,
    } = cli.command
    {
        return installation::run_setup(&cli.base_path, listen_port, peer_address);
    }

    if let Command::ConfigurePostfix = cli.command {
        return configure_postfix::run_configure_postfix(&cli.base_path);
    }

    // Load and validate configuration (all subcommands except setup).
    let config = Config::load(&cli.base_path)?;
    if let Err(errors) = config.validate() {
        eprintln!("Configuration validation failed:");
        for error in &errors {
            eprintln!("  - {}", error);
        }
        std::process::exit(1);
    }

    match cli.command {
        Command::Pipe {
            sasl_user,
            sender,
            recipient,
        } => match application::handle_pipe(&config, &sasl_user, &sender, &recipient) {
            Ok(_outcome) => std::process::exit(0),
            Err(e) => {
                eprintln!("{}", e.message);
                std::process::exit(e.exit_code);
            }
        },
        Command::NewAlias {
            alias,
            destination,
            description,
        } => {
            let desc = description.join(" ");
            application::handle_new_alias(&config, &alias, &destination, &desc)?;
        }
        Command::Daemon => {
            application::handle_daemon(&config)?;
        }
        Command::Status => {
            let ok = application::handle_status(&config)?;
            if !ok {
                std::process::exit(1);
            }
        }
        Command::Setup { .. } => unreachable!("handled above"),
        Command::ConfigurePostfix => unreachable!("handled above"),
    }

    Ok(())
}
