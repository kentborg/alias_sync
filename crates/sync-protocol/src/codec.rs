//! JSON wire encoding and decoding for sync protocol messages.

use serde::{Serialize, de::DeserializeOwned};

use crate::error::SyncError;
use crate::types::{SyncRequest, SyncResponse};

/// Encode a `SyncRequest` to JSON bytes for transport.
pub fn encode_request<D: Serialize, F: Serialize>(
    request: &SyncRequest<D, F>,
) -> Result<Vec<u8>, SyncError> {
    serde_json::to_vec(request).map_err(|e| SyncError::Codec(e.to_string()))
}

/// Decode a `SyncRequest` from JSON bytes received via transport.
pub fn decode_request<D: DeserializeOwned, F: DeserializeOwned>(
    bytes: &[u8],
) -> Result<SyncRequest<D, F>, SyncError> {
    serde_json::from_slice(bytes).map_err(|e| SyncError::Codec(e.to_string()))
}

/// Encode a `SyncResponse` to JSON bytes for transport.
pub fn encode_response(response: &SyncResponse) -> Result<Vec<u8>, SyncError> {
    serde_json::to_vec(response).map_err(|e| SyncError::Codec(e.to_string()))
}

/// Decode a `SyncResponse` from JSON bytes received via transport.
pub fn decode_response(bytes: &[u8]) -> Result<SyncResponse, SyncError> {
    serde_json::from_slice(bytes).map_err(|e| SyncError::Codec(e.to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[path = "codec_tests.rs"]
mod tests;
