#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use std::io::{Cursor, Read, Write};
use tempfile::TempDir;

// ── Helper functions ────────────────────────────────────────────────────

/// Normalize path to match SCRIPT_NAMES format (with ./ prefix).
fn normalize_path(path: &str) -> String {
    if path.starts_with("./") {
        path.to_string()
    } else {
        format!("./{}", path)
    }
}

/// Build a minimal control.tar.xz with the given entries.
fn build_control_tar_xz(entries: &[(&str, &[u8])]) -> Vec<u8> {
    // Build tar archive
    let mut tar_buf = Vec::new();
    {
        let mut builder = tar::Builder::new(&mut tar_buf);
        for (path, content) in entries {
            let mut header = tar::Header::new_gnu();
            // Ensure path has ./ prefix to match what process_control_archive expects
            let normalized_path = if path.starts_with("./") {
                path.to_string()
            } else {
                format!("./{}", path)
            };
            header.set_path(&normalized_path).unwrap();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_cksum();
            builder.append(&header, Cursor::new(content)).unwrap();
        }
        builder.finish().unwrap();
    }

    // Compress with xz
    let mut compressed = Vec::new();
    {
        let mut encoder = xz2::write::XzEncoder::new(&mut compressed, 6);
        encoder.write_all(&tar_buf).unwrap();
        encoder.finish().unwrap();
    }

    compressed
}

/// Build a minimal synthetic .deb (ar archive with debian-binary + control.tar.xz + data.tar.xz).
fn build_synthetic_deb(control_entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut deb_buf = Vec::new();
    let mut builder = ar::Builder::new(&mut deb_buf);

    // debian-binary
    let debian_binary = b"2.0\n";
    let mut header = ar::Header::new(b"debian-binary".to_vec(), debian_binary.len() as u64);
    header.set_mode(0o100644);
    header.set_uid(0);
    header.set_gid(0);
    builder.append(&header, Cursor::new(debian_binary)).unwrap();

    // control.tar.xz
    let control_tar_xz = build_control_tar_xz(control_entries);
    let mut header = ar::Header::new(b"control.tar.xz".to_vec(), control_tar_xz.len() as u64);
    header.set_mode(0o100644);
    header.set_uid(0);
    header.set_gid(0);
    builder
        .append(&header, Cursor::new(&control_tar_xz))
        .unwrap();

    // data.tar.xz (empty)
    let mut data_tar = Vec::new();
    {
        let mut tar_builder = tar::Builder::new(&mut data_tar);
        tar_builder.finish().unwrap();
    }
    let mut data_tar_xz = Vec::new();
    {
        let mut encoder = xz2::write::XzEncoder::new(&mut data_tar_xz, 6);
        encoder.write_all(&data_tar).unwrap();
        encoder.finish().unwrap();
    }
    let mut header = ar::Header::new(b"data.tar.xz".to_vec(), data_tar_xz.len() as u64);
    header.set_mode(0o100644);
    header.set_uid(0);
    header.set_gid(0);
    builder.append(&header, Cursor::new(&data_tar_xz)).unwrap();

    deb_buf
}

// ── find_deb tests ──────────────────────────────────────────────────────

#[test]
fn find_deb_selects_newest() {
    let temp_dir = TempDir::new().unwrap();
    let dir_path = temp_dir.path();

    // Create first file
    let file1 = dir_path.join("alias-sync_0.1.0_amd64.deb");
    std::fs::write(&file1, b"old").unwrap();

    // Sleep to ensure different mtime
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Create second file (newer)
    let file2 = dir_path.join("alias-sync_0.2.0_amd64.deb");
    std::fs::write(&file2, b"new").unwrap();

    // find_deb should return the newer file
    let result = find_deb(dir_path).unwrap();
    assert_eq!(result, file2);
}

#[test]
fn find_deb_empty_dir_fails() {
    let temp_dir = TempDir::new().unwrap();
    let result = find_deb(temp_dir.path());
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(err_msg.contains("no alias-sync"));
}

#[test]
fn find_deb_no_match_fails() {
    let temp_dir = TempDir::new().unwrap();
    let other_file = temp_dir.path().join("something_else.deb");
    std::fs::write(other_file, b"test").unwrap();

    let result = find_deb(temp_dir.path());
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(err_msg.contains("no alias-sync"));
}

// ── process_control_archive tests ───────────────────────────────────────

#[test]
fn process_control_archive_injects_scripts() {
    // Build a simple control.tar.xz
    let control_content = b"Package: alias-sync\nVersion: 0.1.0\n";
    let control_tar_xz = build_control_tar_xz(&[("./control", control_content)]);

    // Process it
    let script_content = b"#!/bin/sh\necho test";
    let result =
        process_control_archive(&control_tar_xz, script_content, "control.tar.xz").unwrap();

    // Decompress and verify
    let mut decompressed = Vec::new();
    {
        let mut decoder = xz2::read::XzDecoder::new(&result[..]);
        decoder.read_to_end(&mut decompressed).unwrap();
    }

    // Read tar entries and collect their data
    let mut tar = tar::Archive::new(Cursor::new(&decompressed));
    let mut entry_data: Vec<(String, u32, Vec<u8>)> = Vec::new();
    for entry_result in tar.entries().unwrap() {
        let mut entry = entry_result.unwrap();
        let path = normalize_path(entry.path().unwrap().to_str().unwrap());
        let mode = entry.header().mode().unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entry_data.push((path, mode, data));
    }

    // Should have 4 entries: control + 3 scripts
    assert_eq!(entry_data.len(), 4);

    // Verify control file is preserved
    assert_eq!(entry_data[0].0, "./control");
    assert_eq!(&entry_data[0].2, control_content);

    // Verify script entries exist with correct content and mode
    for (path, mode, data) in entry_data.iter().skip(1) {
        assert!(SCRIPT_NAMES.contains(&path.as_str()));
        assert_eq!(*mode, 0o755);
        assert_eq!(data, script_content);
    }
}

#[test]
fn process_control_archive_replaces_existing_scripts() {
    // Build control.tar.xz with an existing postinst
    let control_content = b"Package: alias-sync\nVersion: 0.1.0\n";
    let old_script = b"old content";
    let control_tar_xz =
        build_control_tar_xz(&[("./control", control_content), ("./postinst", old_script)]);

    // Process with new script
    let new_script = b"#!/bin/sh\nnew content";
    let result = process_control_archive(&control_tar_xz, new_script, "control.tar.xz").unwrap();

    // Decompress and verify
    let mut decompressed = Vec::new();
    {
        let mut decoder = xz2::read::XzDecoder::new(&result[..]);
        decoder.read_to_end(&mut decompressed).unwrap();
    }

    // Read tar entries and collect their data
    let mut tar = tar::Archive::new(Cursor::new(&decompressed));
    let mut entry_data: Vec<(String, Vec<u8>)> = Vec::new();
    for entry_result in tar.entries().unwrap() {
        let mut entry = entry_result.unwrap();
        let path = normalize_path(entry.path().unwrap().to_str().unwrap());
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entry_data.push((path, data));
    }

    // Should have 4 entries: control + 3 scripts (old postinst replaced, not duplicated)
    assert_eq!(entry_data.len(), 4);

    // Count postinst entries (should be exactly 1)
    let postinst_count = entry_data
        .iter()
        .filter(|(path, _)| path == "./postinst")
        .count();
    assert_eq!(postinst_count, 1);

    // Verify postinst has new content, not old
    for (path, data) in &entry_data {
        if path == "./postinst" {
            assert_eq!(data, new_script);
            assert_ne!(data, old_script);
        }
    }
}

#[test]
fn process_control_archive_rejects_non_xz() {
    let result = process_control_archive(&[], b"test", "control.tar.gz");
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(err_msg.contains("only xz compression"));
}

// ── inject_scripts tests ────────────────────────────────────────────────

#[test]
fn inject_scripts_round_trip() {
    let temp_dir = TempDir::new().unwrap();
    let deb_path = temp_dir.path().join("test.deb");

    // Build a synthetic .deb
    let control_content = b"Package: alias-sync\nVersion: 0.1.0\n";
    let deb_data = build_synthetic_deb(&[("./control", control_content)]);
    std::fs::write(&deb_path, &deb_data).unwrap();

    // Inject scripts
    let script_content = b"fake-binary-content";
    inject_scripts(&deb_path, script_content).unwrap();

    // Read back the .deb
    let modified_deb = std::fs::read(&deb_path).unwrap();
    let mut cursor = Cursor::new(&modified_deb);
    let mut archive = ar::Archive::new(&mut cursor);

    // Find and extract control.tar.xz
    let mut control_tar_xz_data = None;
    while let Some(entry_result) = archive.next_entry() {
        let mut entry = entry_result.unwrap();
        let name = String::from_utf8_lossy(entry.header().identifier());
        if name.starts_with("control.tar") {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            control_tar_xz_data = Some(data);
            break;
        }
    }

    assert!(control_tar_xz_data.is_some());
    let control_tar_xz = control_tar_xz_data.unwrap();

    // Decompress
    let mut decompressed = Vec::new();
    {
        let mut decoder = xz2::read::XzDecoder::new(&control_tar_xz[..]);
        decoder.read_to_end(&mut decompressed).unwrap();
    }

    // Read tar entries and collect their data
    let mut tar = tar::Archive::new(Cursor::new(&decompressed));
    let mut entry_data: Vec<(String, u32, Vec<u8>)> = Vec::new();
    for entry_result in tar.entries().unwrap() {
        let mut entry = entry_result.unwrap();
        let path = normalize_path(entry.path().unwrap().to_str().unwrap());
        let mode = entry.header().mode().unwrap();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        entry_data.push((path, mode, data));
    }

    // Verify all three scripts are present
    let script_paths: Vec<String> = entry_data
        .iter()
        .filter_map(|(path, _, _)| {
            if SCRIPT_NAMES.contains(&path.as_str()) {
                Some(path.clone())
            } else {
                None
            }
        })
        .collect();

    assert_eq!(script_paths.len(), 3);
    assert!(script_paths.contains(&"./postinst".to_string()));
    assert!(script_paths.contains(&"./prerm".to_string()));
    assert!(script_paths.contains(&"./postrm".to_string()));

    // Verify content and mode for each script
    for (path, mode, data) in &entry_data {
        if SCRIPT_NAMES.contains(&path.as_str()) {
            assert_eq!(*mode, 0o755);
            assert_eq!(data, script_content);
        }
    }
}
