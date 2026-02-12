//! Build tool: inject compiled maintainer scripts into a .deb package.
//!
//! cargo-deb cannot handle binary (non-UTF-8) maintainer scripts, so
//! this tool post-processes the .deb to inject the compiled
//! maintainer_scripts binary as postinst, prerm, and postrm into the
//! control archive.
//!
//! Usage: inject_deb_scripts <DEB_DIR> <SCRIPTS_BINARY>

use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

const SCRIPT_NAMES: &[&str] = &["./postinst", "./prerm", "./postrm"];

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

    let deb_path = find_deb(deb_dir)?;
    let scripts = std::fs::read(scripts_path)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", scripts_path.display()))?;

    inject_scripts(&deb_path, &scripts)?;
    eprintln!("Built: {}", deb_path.display());
    Ok(())
}

/// Find the newest `alias-sync_*.deb` in the given directory.
fn find_deb(dir: &Path) -> anyhow::Result<PathBuf> {
    let pattern = dir.join("alias-sync_*.deb");
    let pattern_str = pattern
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("non-UTF-8 path: {}", dir.display()))?;

    let mut entries: Vec<PathBuf> = glob::glob(pattern_str)
        .map_err(|e| anyhow::anyhow!("invalid glob pattern: {e}"))?
        .filter_map(Result::ok)
        .collect();

    if entries.is_empty() {
        anyhow::bail!("no alias-sync_*.deb found in {}", dir.display());
    }

    // Sort by modification time, newest first.
    entries.sort_by(|a, b| {
        let mtime = |p: &Path| {
            p.metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        };
        mtime(b).cmp(&mtime(a))
    });

    entries
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no .deb found"))
}

/// Read the .deb, inject scripts into the control archive, write it back.
fn inject_scripts(deb_path: &Path, scripts: &[u8]) -> anyhow::Result<()> {
    let deb_data = std::fs::read(deb_path)
        .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", deb_path.display()))?;

    let mut cursor = Cursor::new(&deb_data);
    let mut archive = ar::Archive::new(&mut cursor);

    // Read all ar members into memory.
    let mut members: Vec<(String, Vec<u8>)> = Vec::new();
    while let Some(entry) = archive.next_entry() {
        let mut entry = entry.map_err(|e| anyhow::anyhow!("error reading ar entry: {e}"))?;
        let name = String::from_utf8_lossy(entry.header().identifier()).into_owned();
        let mut data = Vec::new();
        entry
            .read_to_end(&mut data)
            .map_err(|e| anyhow::anyhow!("error reading ar member '{name}': {e}"))?;
        members.push((name, data));
    }

    // Process: modify control.tar.xz, keep others as-is.
    let mut output = Vec::new();
    {
        let mut builder = ar::Builder::new(&mut output);
        for (name, data) in &members {
            let processed = if name.starts_with("control.tar") {
                process_control_archive(data, scripts, name)?
            } else {
                data.clone()
            };
            let mut header = ar::Header::new(name.as_bytes().to_vec(), processed.len() as u64);
            header.set_mode(0o100644);
            header.set_uid(0);
            header.set_gid(0);
            builder
                .append(&header, Cursor::new(&processed))
                .map_err(|e| anyhow::anyhow!("error writing ar member '{name}': {e}"))?;
        }
    }

    std::fs::write(deb_path, &output)
        .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", deb_path.display()))?;
    Ok(())
}

/// Decompress the control archive, inject script entries, recompress.
fn process_control_archive(
    data: &[u8],
    scripts: &[u8],
    archive_name: &str,
) -> anyhow::Result<Vec<u8>> {
    // Decompress xz.
    if !archive_name.ends_with(".xz") {
        anyhow::bail!(
            "expected control.tar.xz but got '{archive_name}'; \
             only xz compression is supported"
        );
    }
    let mut decompressed = Vec::new();
    {
        let mut decoder = xz2::read::XzDecoder::new(data);
        decoder
            .read_to_end(&mut decompressed)
            .map_err(|e| anyhow::anyhow!("xz decompression failed: {e}"))?;
    }

    // Read existing tar entries, skipping any existing script entries.
    let mut entries_data: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    {
        let mut tar = tar::Archive::new(Cursor::new(&decompressed));
        for entry in tar
            .entries()
            .map_err(|e| anyhow::anyhow!("tar read error: {e}"))?
        {
            let mut entry = entry.map_err(|e| anyhow::anyhow!("tar entry error: {e}"))?;
            let path = entry
                .path()
                .map_err(|e| anyhow::anyhow!("tar path error: {e}"))?
                .to_string_lossy()
                .into_owned();

            // Skip existing script entries — we'll add fresh ones.
            if SCRIPT_NAMES.iter().any(|s| *s == path) {
                continue;
            }

            let raw_header = entry.header().as_bytes().to_vec();
            let mut content = Vec::new();
            entry
                .read_to_end(&mut content)
                .map_err(|e| anyhow::anyhow!("tar read error for '{path}': {e}"))?;
            entries_data.push((raw_header, content));
        }
    }

    // Rebuild the tar archive.
    let mut tar_buf = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_buf);

        // Re-add existing entries.
        for (raw_header, content) in &entries_data {
            let header = tar::Header::from_byte_slice(raw_header);
            builder
                .append(header, Cursor::new(content))
                .map_err(|e| anyhow::anyhow!("tar write error: {e}"))?;
        }

        // Append the three script entries.
        for name in SCRIPT_NAMES {
            let mut header = tar::Header::new_gnu();
            header.set_path(name)?;
            header.set_size(scripts.len() as u64);
            header.set_mode(0o755);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append(&header, Cursor::new(scripts))
                .map_err(|e| anyhow::anyhow!("tar write error for '{name}': {e}"))?;
        }

        builder
            .finish()
            .map_err(|e| anyhow::anyhow!("tar finish error: {e}"))?;
    }

    // Recompress as xz.
    let mut compressed = Vec::new();
    {
        let mut encoder = xz2::write::XzEncoder::new(&mut compressed, 6);
        encoder
            .write_all(&tar_buf)
            .map_err(|e| anyhow::anyhow!("xz compression failed: {e}"))?;
        encoder
            .finish()
            .map_err(|e| anyhow::anyhow!("xz finish failed: {e}"))?;
    }

    Ok(compressed)
}
