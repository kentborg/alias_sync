#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use super::*;

#[test]
fn round_trip() {
    let data = b"hello, peer!";
    let mut buf = Vec::new();
    write_frame(&mut buf, data).unwrap();
    let mut reader = Cursor::new(buf);
    let result = read_frame(&mut reader).unwrap();
    assert_eq!(result, data);
}

#[test]
fn empty_payload() {
    let mut buf = Vec::new();
    write_frame(&mut buf, b"").unwrap();
    assert_eq!(buf.len(), HEADER_SIZE); // just the header
    let mut reader = Cursor::new(buf);
    let result = read_frame(&mut reader).unwrap();
    assert!(result.is_empty());
}

#[test]
fn max_size_payload() {
    let data = vec![0xAB; MAX_PAYLOAD_SIZE];
    let mut buf = Vec::new();
    write_frame(&mut buf, &data).unwrap();
    assert_eq!(buf.len(), HEADER_SIZE + MAX_PAYLOAD_SIZE);
    let mut reader = Cursor::new(buf);
    let result = read_frame(&mut reader).unwrap();
    assert_eq!(result.len(), MAX_PAYLOAD_SIZE);
}

#[test]
fn write_oversized_rejected() {
    let data = vec![0u8; MAX_PAYLOAD_SIZE + 1];
    let mut buf = Vec::new();
    let err = write_frame(&mut buf, &data).unwrap_err();
    match err {
        TransportError::MessageTooLarge { size, max } => {
            assert_eq!(size, MAX_PAYLOAD_SIZE + 1);
            assert_eq!(max, MAX_PAYLOAD_SIZE);
        }
        other => panic!("expected MessageTooLarge, got: {other}"),
    }
}

#[test]
fn read_oversized_rejected() {
    // Craft a header declaring a size beyond the limit.
    let declared: u32 = (MAX_PAYLOAD_SIZE + 1) as u32;
    let header = declared.to_be_bytes();
    let mut reader = Cursor::new(header.to_vec());
    let err = read_frame(&mut reader).unwrap_err();
    match err {
        TransportError::MessageTooLarge { size, max } => {
            assert_eq!(size, MAX_PAYLOAD_SIZE + 1);
            assert_eq!(max, MAX_PAYLOAD_SIZE);
        }
        other => panic!("expected MessageTooLarge, got: {other}"),
    }
}

#[test]
fn truncated_header() {
    let mut reader = Cursor::new(vec![0u8; 2]); // only 2 of 4 header bytes
    let err = read_frame(&mut reader).unwrap_err();
    match err {
        TransportError::InvalidFraming(msg) => {
            assert!(msg.contains("header"), "message: {msg}");
        }
        other => panic!("expected InvalidFraming, got: {other}"),
    }
}

#[test]
fn truncated_payload() {
    // Header says 100 bytes, but only 10 bytes of payload follow.
    let mut buf = Vec::new();
    buf.extend_from_slice(&100u32.to_be_bytes());
    buf.extend_from_slice(&[0u8; 10]);
    let mut reader = Cursor::new(buf);
    let err = read_frame(&mut reader).unwrap_err();
    match err {
        TransportError::InvalidFraming(msg) => {
            assert!(msg.contains("payload"), "message: {msg}");
        }
        other => panic!("expected InvalidFraming, got: {other}"),
    }
}

#[test]
fn multiple_frames() {
    let mut buf = Vec::new();
    write_frame(&mut buf, b"first").unwrap();
    write_frame(&mut buf, b"second").unwrap();
    let mut reader = Cursor::new(buf);
    assert_eq!(read_frame(&mut reader).unwrap(), b"first");
    assert_eq!(read_frame(&mut reader).unwrap(), b"second");
}
