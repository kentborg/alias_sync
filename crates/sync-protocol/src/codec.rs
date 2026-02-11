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
mod tests {
    use super::*;

    #[test]
    fn request_round_trip() {
        let req = SyncRequest {
            expected_fingerprint: "abc123".to_string(),
            new_content: b"payload".to_vec(),
        };
        let bytes = encode_request(&req).unwrap();
        let decoded: SyncRequest<Vec<u8>, String> = decode_request(&bytes).unwrap();
        assert_eq!(req, decoded);
    }

    #[test]
    fn response_round_trip_all_variants() {
        let variants = vec![
            SyncResponse::Committed,
            SyncResponse::AlreadyDone,
            SyncResponse::Busy,
            SyncResponse::Mismatch,
            SyncResponse::Error("oops".into()),
        ];
        for variant in variants {
            let bytes = encode_response(&variant).unwrap();
            let decoded = decode_response(&bytes).unwrap();
            assert_eq!(variant, decoded);
        }
    }

    #[test]
    fn decode_request_invalid_input() {
        let result = decode_request::<Vec<u8>, String>(b"not json at all");
        assert!(result.is_err());
        let err = result.unwrap_err();
        match &err {
            SyncError::Codec(msg) => assert!(!msg.is_empty()),
            other => panic!("expected Codec error, got: {other}"),
        }
    }

    #[test]
    fn decode_response_invalid_input() {
        let result = decode_response(b"{\"bogus\": true}");
        assert!(result.is_err());
        let err = result.unwrap_err();
        match &err {
            SyncError::Codec(msg) => assert!(!msg.is_empty()),
            other => panic!("expected Codec error, got: {other}"),
        }
    }
}
