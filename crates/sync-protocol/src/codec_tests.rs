#![allow(clippy::unwrap_used)]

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
