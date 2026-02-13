//! Build tool: inject compiled maintainer scripts into a .deb package.
//!
//! cargo-deb cannot handle binary (non-UTF-8) maintainer scripts, so
//! this tool post-processes the .deb to inject the compiled
//! maintainer_scripts binary as postinst, prerm, and postrm into the
//! control archive.
//!
//! Usage: inject_deb_scripts <DEB_DIR> <SCRIPTS_BINARY>

use alias_sync::modules::deb_inject;
use std::path::Path;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("inject_deb_scripts: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        anyhow::bail!(
            "usage: inject_deb_scripts <DEB_DIR> <SCRIPTS_BINARY>\n  \
             DEB_DIR: directory containing the .deb file\n  \
             SCRIPTS_BINARY: path to the compiled maintainer_scripts binary"
        );
    }
    // Length checked above; these cannot be None.
    let Some(deb_dir_arg) = args.get(1) else {
        anyhow::bail!("missing DEB_DIR argument");
    };
    let Some(scripts_arg) = args.get(2) else {
        anyhow::bail!("missing SCRIPTS_BINARY argument");
    };
    let deb_dir = Path::new(deb_dir_arg);
    let scripts_path = Path::new(scripts_arg);

    let deb_path = deb_inject::find_deb(deb_dir)?;
    let scripts = std::fs::read(scripts_path)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", scripts_path.display()))?;

    deb_inject::inject_scripts(&deb_path, &scripts)?;
    eprintln!("Built: {}", deb_path.display());
    Ok(())
}
