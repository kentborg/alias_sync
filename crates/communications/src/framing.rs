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
#[path = "framing_tests.rs"]
mod tests;
