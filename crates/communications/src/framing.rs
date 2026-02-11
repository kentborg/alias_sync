//! Length-prefixed message framing over byte streams.
//!
//! Wire format: 4-byte big-endian payload length followed by payload bytes.

use std::io::{Read, Write};

use crate::error::TransportError;

/// Maximum payload size: 1 MiB.
pub const MAX_PAYLOAD_SIZE: usize = 1_048_576;

/// Length of the frame header (4 bytes for the big-endian payload length).
const HEADER_SIZE: usize = 4;

/// Write a length-prefixed frame to the given writer.
///
/// Returns `MessageTooLarge` if `payload` exceeds `MAX_PAYLOAD_SIZE`.
pub fn write_frame(writer: &mut dyn Write, payload: &[u8]) -> Result<(), TransportError> {
    let size = payload.len();
    if size > MAX_PAYLOAD_SIZE {
        return Err(TransportError::MessageTooLarge {
            size,
            max: MAX_PAYLOAD_SIZE,
        });
    }

    // Safe: size <= MAX_PAYLOAD_SIZE (1 MiB) which fits in u32.
    #[allow(clippy::cast_possible_truncation)]
    let len_bytes = (size as u32).to_be_bytes();
    writer.write_all(&len_bytes)?;
    writer.write_all(payload)?;
    writer.flush()?;
    Ok(())
}

/// Read a length-prefixed frame from the given reader.
///
/// Returns `MessageTooLarge` if the declared length exceeds `MAX_PAYLOAD_SIZE`,
/// or `InvalidFraming` if the stream ends before the full frame is read.
pub fn read_frame(reader: &mut dyn Read) -> Result<Vec<u8>, TransportError> {
    let mut header = [0u8; HEADER_SIZE];
    reader.read_exact(&mut header).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            TransportError::InvalidFraming("truncated frame header".into())
        } else {
            TransportError::Io(e)
        }
    })?;

    let size = u32::from_be_bytes(header) as usize;
    if size > MAX_PAYLOAD_SIZE {
        return Err(TransportError::MessageTooLarge {
            size,
            max: MAX_PAYLOAD_SIZE,
        });
    }

    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            TransportError::InvalidFraming("truncated payload".into())
        } else {
            TransportError::Io(e)
        }
    })?;

    Ok(payload)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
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
}
