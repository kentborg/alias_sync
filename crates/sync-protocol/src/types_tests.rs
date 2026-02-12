#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn sync_request_round_trip() {
    let req = SyncRequest {
        expected_fingerprint: "abc123".to_string(),
        new_content: b"hello world".to_vec(),
    };
    let json = serde_json::to_string(&req).unwrap();
    let decoded: SyncRequest<Vec<u8>, String> = serde_json::from_str(&json).unwrap();
    assert_eq!(req, decoded);
}

#[test]
fn sync_response_round_trip_all_variants() {
    let variants = vec![
        SyncResponse::Committed,
        SyncResponse::AlreadyDone,
        SyncResponse::Busy,
        SyncResponse::Mismatch,
        SyncResponse::Error("something broke".into()),
    ];
    for variant in variants {
        let json = serde_json::to_string(&variant).unwrap();
        let decoded: SyncResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(variant, decoded);
    }
}

#[test]
fn transaction_record_round_trip() {
    let rec = TransactionRecord {
        id: "tx-001".to_string(),
        state: TransactionState::Staged,
        expected_fingerprint: "fp-old".to_string(),
        new_content: b"new data".to_vec(),
    };
    let json = serde_json::to_string(&rec).unwrap();
    let decoded: TransactionRecord<Vec<u8>, String> = serde_json::from_str(&json).unwrap();
    assert_eq!(rec, decoded);
}

#[test]
fn transaction_state_round_trip() {
    for state in [TransactionState::Staged, TransactionState::Sent] {
        let json = serde_json::to_string(&state).unwrap();
        let decoded: TransactionState = serde_json::from_str(&json).unwrap();
        assert_eq!(state, decoded);
    }
}
