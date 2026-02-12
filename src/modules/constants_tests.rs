use super::*;

#[test]
fn pkg_name_is_set() {
    assert!(!PKG_NAME.is_empty());
}

#[test]
fn paths_contain_pkg_name() {
    assert!(VAR_LIB_DIR.contains(PKG_NAME));
    assert!(ALIAS_FILE_PATH.contains(PKG_NAME));
    assert!(CONFIG_DIR.contains(PKG_NAME));
    assert!(SERVER_PID_PATH.contains(PKG_NAME));
    assert!(SYNC_LOCK_PATH.contains(PKG_NAME));
}

#[test]
fn timeouts_are_positive() {
    assert!(!CONNECT_TIMEOUT.is_zero());
    assert!(!REQUEST_TIMEOUT.is_zero());
    assert!(!INITIAL_RETRY_INTERVAL.is_zero());
    assert!(!MAX_RETRY_INTERVAL.is_zero());
    assert!(!CERT_POLL_INTERVAL_DEGRADED.is_zero());
    assert!(!CERT_POLL_INTERVAL_HEALTHY.is_zero());
    assert!(!SYNC_RETRY_DELAY.is_zero());
}

#[test]
fn cert_poll_degraded_is_faster() {
    assert!(CERT_POLL_INTERVAL_DEGRADED < CERT_POLL_INTERVAL_HEALTHY);
}
