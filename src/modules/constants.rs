//! Program name and derived paths.
//!
//! All paths that depend on the program name are defined here, derived from
//! `CARGO_PKG_NAME`. To rename the program, change `name` in `Cargo.toml`.

/// The program name, from Cargo.toml.
pub const PKG_NAME: &str = env!("CARGO_PKG_NAME");

/// Directory for persistent state (staged/sent files, alias file).
/// `/var/lib/{PKG_NAME}/`
pub fn var_lib_dir() -> String {
    format!("/var/lib/{}/", PKG_NAME)
}

/// The managed alias file path.
/// `/var/lib/{PKG_NAME}/auto_aliases`
pub fn alias_file_path() -> String {
    format!("/var/lib/{}/auto_aliases", PKG_NAME)
}

/// Directory for configuration and mTLS keys.
/// `/etc/{PKG_NAME}/`
pub fn etc_dir() -> String {
    format!("/etc/{}/", PKG_NAME)
}

/// PID file for the daemon server.
/// `/var/run/{PKG_NAME}_server.pid`
pub fn server_pid_path() -> String {
    format!("/var/run/{}_server.pid", PKG_NAME)
}

/// PID file for the client (ensures single editor).
/// `/var/run/{PKG_NAME}_client.pid`
pub fn client_pid_path() -> String {
    format!("/var/run/{}_client.pid", PKG_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkg_name_is_set() {
        assert!(!PKG_NAME.is_empty());
    }

    #[test]
    fn paths_contain_pkg_name() {
        assert!(var_lib_dir().contains(PKG_NAME));
        assert!(alias_file_path().contains(PKG_NAME));
        assert!(etc_dir().contains(PKG_NAME));
        assert!(server_pid_path().contains(PKG_NAME));
        assert!(client_pid_path().contains(PKG_NAME));
    }
}
