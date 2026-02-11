//! Multi-call binary simulating Postfix tools and system commands.
//!
//! Dispatches on argv\[0\] via symlinks. Used in debug and testing
//! environments. Never included in the .deb package.

fn main() {
    let argv0 = std::env::args()
        .next()
        .unwrap_or_else(|| String::from("mock_commands"));

    // Extract the binary name from the full path
    let name = std::path::Path::new(&argv0)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mock_commands");

    match name {
        "sendmail" | "postconf" | "postalias" | "postmap" | "postfix" | "adduser" | "deluser"
        | "getent" | "chown" | "chmod" | "systemctl" => {
            eprintln!("mock_commands: {} not yet implemented", name);
            std::process::exit(1);
        }
        _ => {
            eprintln!(
                "mock_commands: unknown command '{}'. \
                 Link or rename this binary to a supported command name.",
                name
            );
            std::process::exit(1);
        }
    }
}
