//! Application wiring: alias creation flow, conflict detection, daemon main loop.
//!
//! This module bridges the generic sync-protocol crate with the alias-file-specific
//! storage, the communications transport, and the CLI/pipe entry points. It implements
//! `SyncStorage`, `TransactionStore`, and `SyncLock` for alias files, defines the
//! application-layer wire format, and provides handlers for every subcommand.

use std::fs;
use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use alias_file::{AliasEntry, validate_alias_name};
use communications::{CertMaterial, PeerListener, PeerTransport, Timeouts, TlsState};
use sync_protocol::{
    BoxError, SyncEngine, SyncError, SyncLock, SyncOutcome, SyncRequest, SyncResponse, SyncStorage,
    TransactionRecord, TransactionStore, Transport,
};

use crate::modules::cert_watch::CertWatcher;
use crate::modules::constants::{
    CONNECT_TIMEOUT, INITIAL_RETRY_INTERVAL, MAX_RETRY_INTERVAL, PEER_CERT, REQUEST_TIMEOUT,
    SERVER_CERT, SERVER_KEY, SYNC_CONNECT_ATTEMPTS, SYNC_RETRY_DELAY,
};
use crate::modules::email_auth;
use crate::modules::email_format;
use crate::modules::postfix;
use crate::modules::runtime_config::Config;

// ── Today's date ────────────────────────────────────────────────────

/// Get today's date as a NaiveDate.
///
/// chrono is compiled with `default-features = false` (no clock feature),
/// so we derive the date from SystemTime.
fn today() -> chrono::NaiveDate {
    chrono::Utc::now().date_naive()
}

// ── Sysexits codes (used by handle_pipe) ────────────────────────────

const EX_DATAERR: i32 = 65;
const EX_UNAVAILABLE: i32 = 69;
const EX_SOFTWARE: i32 = 70;
const EX_TEMPFAIL: i32 = 75;
const EX_NOPERM: i32 = 77;

// ── AliasStorage ────────────────────────────────────────────────────

/// Application-specific storage: reads/writes the alias file, normalizing on read
/// and running postalias on write.
pub struct AliasStorage {
    alias_file_path: PathBuf,
    /// When true, skip the postalias call after writing. Used by tests where
    /// postalias is unavailable.
    skip_postalias: bool,
}

impl AliasStorage {
    pub fn new(alias_file_path: PathBuf) -> Self {
        Self {
            alias_file_path,
            skip_postalias: false,
        }
    }

    /// Create storage that skips postalias on write (for tests).
    #[cfg(test)]
    fn new_without_postalias(alias_file_path: PathBuf) -> Self {
        Self {
            alias_file_path,
            skip_postalias: true,
        }
    }
}

impl SyncStorage for AliasStorage {
    type Data = String;
    type Fingerprint = String;

    fn read(&self) -> Result<String, BoxError> {
        let raw = fs::read_to_string(&self.alias_file_path)
            .map_err(|e| format!("failed to read {}: {e}", self.alias_file_path.display()))?;
        let (parsed, _warnings) = alias_file::parse(&raw);
        Ok(parsed.serialize())
    }

    fn fingerprint(&self, data: &String) -> Result<String, BoxError> {
        Ok(alias_file::fingerprint(data.as_bytes()))
    }

    fn write(&self, data: &String) -> Result<(), BoxError> {
        // Atomic write: write to temp file, rename into place.
        let pid = std::process::id();
        let tmp_path = PathBuf::from(format!("{}.tmp.{pid}", self.alias_file_path.display()));

        // Read current file for rollback.
        let previous = fs::read_to_string(&self.alias_file_path).ok();

        fs::write(&tmp_path, data)
            .map_err(|e| format!("failed to write temp file {}: {e}", tmp_path.display()))?;
        fs::rename(&tmp_path, &self.alias_file_path)
            .map_err(|e| format!("failed to rename temp file: {e}"))?;

        // Run postalias; on failure, attempt rollback.
        if self.skip_postalias {
            return Ok(());
        }
        if let Err(e) = postfix::run_postalias(&self.alias_file_path) {
            log::error!(
                "postalias failed after writing {}: {e}",
                self.alias_file_path.display()
            );
            if let Some(prev) = previous
                && let Err(rollback_err) = fs::write(&self.alias_file_path, prev)
            {
                log::error!("rollback also failed: {rollback_err}");
            }
            return Err(format!("postalias failed: {e}").into());
        }

        Ok(())
    }
}

// ── FileTransactionStore ────────────────────────────────────────────

/// Persists transaction records as files in the var_lib directory.
///
/// File naming: `staged.{pid}_{txn_id}` / `sent.{pid}_{txn_id}`
pub struct FileTransactionStore {
    dir: PathBuf,
}

impl FileTransactionStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Find the file path for a transaction by scanning for its ID suffix.
    fn find_file(&self, id: &str) -> Result<Option<PathBuf>, BoxError> {
        let entries = fs::read_dir(&self.dir).map_err(|e| format!("failed to read dir: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("dir entry error: {e}"))?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.ends_with(id)
                && (name_str.starts_with("staged.") || name_str.starts_with("sent."))
            {
                return Ok(Some(entry.path()));
            }
        }
        Ok(None)
    }
}

impl TransactionStore<String, String> for FileTransactionStore {
    fn persist_staged(&self, record: &TransactionRecord<String, String>) -> Result<(), BoxError> {
        let pid = std::process::id();
        let filename = format!("staged.{pid}_{}", record.id);
        let path = self.dir.join(filename);
        let json = serde_json::to_string(record)
            .map_err(|e| format!("failed to serialize transaction: {e}"))?;
        fs::write(&path, json).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        Ok(())
    }

    fn mark_sent(&self, id: &str) -> Result<(), BoxError> {
        let current = self
            .find_file(id)?
            .ok_or_else(|| format!("transaction {id} not found"))?;

        // Load the record, update state to Sent, write it back.
        let json = fs::read_to_string(&current)
            .map_err(|e| format!("failed to read {}: {e}", current.display()))?;
        let mut record: TransactionRecord<String, String> =
            serde_json::from_str(&json).map_err(|e| format!("failed to parse transaction: {e}"))?;
        record.state = sync_protocol::TransactionState::Sent;
        let updated_json = serde_json::to_string(&record)
            .map_err(|e| format!("failed to serialize transaction: {e}"))?;

        // Rename file from staged.* to sent.*.
        let name = current
            .file_name()
            .ok_or("no filename")?
            .to_string_lossy()
            .to_string();
        let new_name = name.replacen("staged.", "sent.", 1);
        let new_path = self.dir.join(new_name);

        // Write updated JSON to new path.
        fs::write(&new_path, updated_json)
            .map_err(|e| format!("failed to write {}: {e}", new_path.display()))?;
        // Delete old file.
        fs::remove_file(&current)
            .map_err(|e| format!("failed to remove {}: {e}", current.display()))?;

        Ok(())
    }

    fn load(&self, id: &str) -> Result<Option<TransactionRecord<String, String>>, BoxError> {
        let path = match self.find_file(id)? {
            Some(p) => p,
            None => return Ok(None),
        };
        let json = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let record: TransactionRecord<String, String> = serde_json::from_str(&json)
            .map_err(|e| format!("failed to parse {}: {e}", path.display()))?;
        Ok(Some(record))
    }

    fn delete(&self, id: &str) -> Result<(), BoxError> {
        if let Some(path) = self.find_file(id)? {
            fs::remove_file(&path)
                .map_err(|e| format!("failed to delete {}: {e}", path.display()))?;
        }
        Ok(())
    }

    fn list_stale(&self) -> Result<Vec<String>, BoxError> {
        let mut stale = Vec::new();
        let entries = fs::read_dir(&self.dir).map_err(|e| format!("failed to read dir: {e}"))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("dir entry error: {e}"))?;
            let name = entry.file_name();
            let name_str = name.to_string_lossy().to_string();
            if !name_str.starts_with("sent.") {
                continue;
            }
            // Parse PID from "sent.{pid}_{id}"
            let after_prefix = match name_str.strip_prefix("sent.") {
                Some(s) => s,
                None => continue,
            };
            let parts: Vec<&str> = after_prefix.splitn(2, '_').collect();
            if parts.len() < 2 {
                continue;
            }
            let Some(pid_str) = parts.first() else {
                continue;
            };
            let Some(txn_id) = parts.get(1) else {
                continue;
            };
            let pid: i32 = match pid_str.parse() {
                Ok(p) => p,
                Err(_) => continue,
            };
            // Check if PID is alive using kill(pid, 0).
            // SAFETY: kill with signal 0 only checks process existence.
            let alive = unsafe { libc::kill(pid, 0) } == 0
                || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
            if !alive {
                stale.push((*txn_id).to_string());
            }
        }
        Ok(stale)
    }
}

// ── FileSyncLock ────────────────────────────────────────────────────

/// File-based exclusive lock for sync operations.
///
/// Uses `File::try_lock()` (stable since Rust 1.75).
pub struct FileSyncLock {
    lock_path: PathBuf,
}

/// Guard that holds the file lock; dropping it releases the lock.
pub struct FileLockGuard {
    _file: fs::File,
}

impl FileSyncLock {
    pub fn new(lock_path: PathBuf) -> Self {
        Self { lock_path }
    }
}

impl SyncLock for FileSyncLock {
    type Guard = FileLockGuard;

    fn try_acquire(&self) -> Result<Option<Self::Guard>, BoxError> {
        let file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&self.lock_path)
            .map_err(|e| format!("failed to open lock file {}: {e}", self.lock_path.display()))?;

        match file.try_lock() {
            Ok(()) => Ok(Some(FileLockGuard { _file: file })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(format!("lock error: {e}").into()),
        }
    }
}

// ── Wire Format ─────────────────────────────────────────────────────

/// Application-layer message envelope for the communications transport.
///
/// The sync-protocol's SyncRequest/SyncResponse are internal types;
/// the wire format adds a `type` tag for dispatch so the listener
/// can distinguish sync requests from status requests.
///
/// The `transaction_id` field on sync requests/responses enables log
/// correlation across the two servers for troubleshooting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum WireMessage {
    #[serde(rename = "sync_request")]
    SyncRequest {
        transaction_id: String,
        timestamp: String,
        expected_fingerprint: String,
        new_content: String,
    },
    #[serde(rename = "sync_response")]
    SyncResponse {
        transaction_id: String,
        result: SyncResult,
    },
    #[serde(rename = "status_request")]
    StatusRequest,
    #[serde(rename = "status_response")]
    StatusResponse {
        fingerprint: String,
        alias_count: usize,
    },
}

/// Result field within a sync response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "result")]
pub enum SyncResult {
    #[serde(rename = "committed")]
    Committed,
    #[serde(rename = "already_done")]
    AlreadyDone,
    #[serde(rename = "busy")]
    Busy,
    #[serde(rename = "mismatch")]
    Mismatch,
    #[serde(rename = "error")]
    Error { message: String },
}

/// Generate a new transaction ID (UUID v4).
fn new_transaction_id() -> String {
    Uuid::new_v4().to_string()
}

/// Get current timestamp in RFC 3339 format.
fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Convert a sync-protocol SyncRequest into a WireMessage.
///
/// Generates a new transaction_id and timestamp for correlation.
fn sync_request_to_wire(req: &SyncRequest<String, String>) -> WireMessage {
    let transaction_id = new_transaction_id();
    let timestamp = now_rfc3339();
    log::info!(
        "initiating sync transaction {}, fingerprint {}",
        transaction_id,
        &req.expected_fingerprint[..std::cmp::min(8, req.expected_fingerprint.len())]
    );
    WireMessage::SyncRequest {
        transaction_id,
        timestamp,
        expected_fingerprint: req.expected_fingerprint.clone(),
        new_content: req.new_content.clone(),
    }
}

/// Convert a WireMessage::SyncRequest back to a sync-protocol SyncRequest.
fn wire_to_sync_request(
    expected_fingerprint: String,
    new_content: String,
) -> SyncRequest<String, String> {
    SyncRequest {
        expected_fingerprint,
        new_content,
    }
}

/// Convert a sync-protocol SyncResponse to a SyncResult.
fn sync_response_to_result(resp: &SyncResponse) -> SyncResult {
    match resp {
        SyncResponse::Committed => SyncResult::Committed,
        SyncResponse::AlreadyDone => SyncResult::AlreadyDone,
        SyncResponse::Busy => SyncResult::Busy,
        SyncResponse::Mismatch => SyncResult::Mismatch,
        SyncResponse::Error(msg) => SyncResult::Error {
            message: msg.clone(),
        },
    }
}

/// Convert a SyncResult back to a sync-protocol SyncResponse.
fn result_to_sync_response(result: &SyncResult) -> SyncResponse {
    match result {
        SyncResult::Committed => SyncResponse::Committed,
        SyncResult::AlreadyDone => SyncResponse::AlreadyDone,
        SyncResult::Busy => SyncResponse::Busy,
        SyncResult::Mismatch => SyncResponse::Mismatch,
        SyncResult::Error { message } => SyncResponse::Error(message.clone()),
    }
}

// ── AppTransport ────────────────────────────────────────────────────

/// Transport wrapper that bridges between sync-protocol's codec format
/// and the application wire format (WireMessage JSON).
///
/// SyncEngine calls `exchange()` with sync-protocol-encoded bytes;
/// AppTransport decodes them, wraps in a WireMessage, serializes to JSON,
/// sends via PeerTransport, receives the JSON response, unwraps the
/// WireMessage, and re-encodes as sync-protocol bytes.
pub struct AppTransport<'a> {
    inner: &'a PeerTransport,
}

impl<'a> AppTransport<'a> {
    pub fn new(inner: &'a PeerTransport) -> Self {
        Self { inner }
    }
}

impl Transport for AppTransport<'_> {
    fn exchange(&self, request_bytes: &[u8]) -> Result<Vec<u8>, BoxError> {
        // Decode sync-protocol request from engine's codec format.
        let sync_req: SyncRequest<String, String> = serde_json::from_slice(request_bytes)
            .map_err(|e| format!("failed to decode sync request: {e}"))?;

        // Wrap in WireMessage.
        let wire_msg = sync_request_to_wire(&sync_req);
        let wire_bytes = serde_json::to_vec(&wire_msg)
            .map_err(|e| format!("failed to encode wire message: {e}"))?;

        // Send via inner transport.
        let response_bytes = self.inner.exchange(&wire_bytes)?;

        // Decode WireMessage response.
        let wire_resp: WireMessage = serde_json::from_slice(&response_bytes)
            .map_err(|e| format!("failed to decode wire response: {e}"))?;

        // Extract SyncResponse and log transaction_id.
        let sync_resp = match wire_resp {
            WireMessage::SyncResponse {
                transaction_id,
                result,
            } => {
                log::info!(
                    "received sync response for transaction {}: {:?}",
                    transaction_id,
                    result
                );
                result_to_sync_response(&result)
            }
            other => {
                return Err(format!("expected sync_response, got {:?}", other).into());
            }
        };

        // Re-encode as sync-protocol codec bytes.
        let resp_bytes = serde_json::to_vec(&sync_resp)
            .map_err(|e| format!("failed to encode sync response: {e}"))?;
        Ok(resp_bytes)
    }
}

// ── Pipe outcome ────────────────────────────────────────────────────

/// Outcome of the pipe subcommand handler.
///
/// main.rs maps these to process exit codes.
#[derive(Debug)]
pub enum PipeOutcome {
    /// Alias created successfully (exit 0).
    Success,
    /// Unauthenticated submission, silently dropped (exit 0).
    SilentDrop,
    /// Peer unreachable; error e-mail sent to user (exit 0).
    ErrorEmailed,
}

/// Error from the pipe handler, carrying a sysexits code.
#[derive(Debug, Error)]
#[error("{message}")]
pub struct PipeError {
    pub exit_code: i32,
    pub message: String,
}

impl PipeError {
    fn new(exit_code: i32, message: impl Into<String>) -> Self {
        Self {
            exit_code,
            message: message.into(),
        }
    }
}

/// Result type for pipe handler — Ok(PipeOutcome) for exit 0,
/// Err(PipeError) for non-zero exits.
pub type PipeResult = std::result::Result<PipeOutcome, PipeError>;

// ── Helper: build transport components ──────────────────────────────

fn load_tls_state(config: &Config) -> Result<TlsState> {
    let config_dir = config.config_dir();
    let key_path = config_dir.join(SERVER_KEY);
    let cert_path = config_dir.join(SERVER_CERT);
    let peer_path = config_dir.join(PEER_CERT);

    let key_pem =
        fs::read(&key_path).with_context(|| format!("failed to read {}", key_path.display()))?;
    let cert_pem =
        fs::read(&cert_path).with_context(|| format!("failed to read {}", cert_path.display()))?;
    let peer_pem = if peer_path.exists() {
        Some(
            fs::read(&peer_path)
                .with_context(|| format!("failed to read {}", peer_path.display()))?,
        )
    } else {
        log::warn!(
            "peer certificate not found at {}; starting in degraded mode",
            peer_path.display()
        );
        None
    };

    let material = CertMaterial::from_pem(&key_pem, &cert_pem, peer_pem.as_deref())
        .with_context(|| "failed to parse certificate material")?;
    let tls_state =
        TlsState::from_material(&material).with_context(|| "failed to build TLS configuration")?;
    Ok(tls_state)
}

fn build_peer_transport(config: &Config, tls_state: Arc<RwLock<TlsState>>) -> PeerTransport {
    PeerTransport::new(
        config.peer_address.clone(),
        tls_state,
        Timeouts {
            connect: CONNECT_TIMEOUT,
            handshake: CONNECT_TIMEOUT,
            request: REQUEST_TIMEOUT,
        },
    )
}

type AppEngine = SyncEngine<AliasStorage, FileTransactionStore, FileSyncLock>;

fn build_engine(config: &Config) -> AppEngine {
    let storage = AliasStorage::new(config.alias_file());
    let txn_store = FileTransactionStore::new(config.var_lib_dir());
    let lock = FileSyncLock::new(config.sync_lock_file());
    SyncEngine::new(storage, txn_store, lock)
}

// ── Prepare callback ────────────────────────────────────────────────

/// Build the prepare callback for adding an alias.
///
/// This runs under the sync lock. It parses the current content,
/// checks for duplicates (Stage 2 conflict detection), adds the entry,
/// and returns the normalized new content.
fn prepare_add(
    current: &str,
    alias: &str,
    destination: &str,
    description: &str,
) -> Result<String, BoxError> {
    let (mut alias_file, _warnings) = alias_file::parse(current);

    // Stage 2: conflict check under lock.
    if alias_file.contains_alias(alias) {
        return Err(format!("alias '{}' already exists in the managed alias file", alias).into());
    }

    let entry = AliasEntry {
        date: today(),
        description: description.to_string(),
        alias: alias.to_string(),
        targets: vec![destination.to_string()],
        extra_fields: None,
    };
    alias_file.add_entry(entry);

    Ok(alias_file.serialize())
}

// ── Sync with retries ───────────────────────────────────────────────

/// Attempt sync with retry on transport errors.
///
/// Returns the SyncOutcome on success, or the last SyncError on failure.
fn sync_with_retries(
    engine: &AppEngine,
    transport: &AppTransport<'_>,
    prepare: impl FnOnce(&String) -> Result<String, BoxError>,
) -> Result<SyncOutcome, SyncError> {
    let result = engine.initiate(transport, prepare);

    match result {
        Ok(outcome) => Ok(outcome),
        Err(SyncError::TransportAfterSend { txn_id, source }) => {
            // Transport failed after send. Retry with the txn_id.
            log::warn!("initial sync transport error: {source}; retrying transaction {txn_id}");

            let mut last_err: SyncError = SyncError::Transport(source);
            for attempt in 1..SYNC_CONNECT_ATTEMPTS {
                log::info!("sync retry attempt {attempt}/{SYNC_CONNECT_ATTEMPTS}");
                thread::sleep(SYNC_RETRY_DELAY);

                match engine.retry_transaction(transport, &txn_id) {
                    Ok(outcome) => return Ok(outcome),
                    Err(SyncError::Transport(e)) => {
                        log::warn!("retry {attempt} transport error: {e}");
                        last_err = SyncError::Transport(e);
                    }
                    Err(e) => {
                        // Non-transport error (mismatch, etc.) — give up.
                        let _ = engine.abandon_transaction(&txn_id);
                        return Err(e);
                    }
                }
            }

            // All retries exhausted. Clean up the transaction file.
            let _ = engine.abandon_transaction(&txn_id);
            Err(last_err)
        }
        Err(e) => Err(e),
    }
}

// ── Subcommand handlers ─────────────────────────────────────────────

/// Handle the `new-alias` subcommand.
pub fn handle_new_alias(
    config: &Config,
    alias: &str,
    destination: &str,
    description: &str,
) -> Result<()> {
    // Validate alias name early.
    let alias =
        validate_alias_name(alias).with_context(|| format!("invalid alias name: {alias}"))?;

    // Stage 1: check external alias maps.
    if postfix::alias_exists_in_external_maps(&alias, &config.alias_file(), config.base_path())? {
        bail!("alias '{alias}' already exists in an external Postfix alias file");
    }

    // Build sync components.
    let engine = build_engine(config);
    let tls_state = Arc::new(RwLock::new(load_tls_state(config)?));
    let peer_transport = build_peer_transport(config, tls_state);
    let app_transport = AppTransport::new(&peer_transport);

    // Sync with retries.
    let alias_owned = alias.clone();
    let dest_owned = destination.to_string();
    let desc_owned = description.to_string();

    let outcome = sync_with_retries(&engine, &app_transport, move |current| {
        prepare_add(current, &alias_owned, &dest_owned, &desc_owned)
    })?;

    match outcome {
        SyncOutcome::Committed => {
            println!("Alias '{alias}' created successfully on both servers.");
        }
        SyncOutcome::AlreadyDone => {
            println!("Alias '{alias}' already exists on both servers (no change needed).");
        }
    }

    Ok(())
}

/// Handle the `pipe` subcommand (Postfix pipe transport).
pub fn handle_pipe(config: &Config, sasl_user: &str, sender: &str, recipient: &str) -> PipeResult {
    // Read e-mail from stdin.
    let mut email_bytes = Vec::new();
    std::io::stdin()
        .read_to_end(&mut email_bytes)
        .map_err(|e| PipeError::new(EX_TEMPFAIL, format!("failed to read stdin: {e}")))?;

    // Authenticate.
    match email_auth::validate_pipe_auth(sasl_user, recipient) {
        Ok(()) => {}
        Err(email_auth::AuthError::Unauthenticated) => {
            log::warn!("pipe: unauthenticated submission from {sender}, dropping");
            return Ok(PipeOutcome::SilentDrop);
        }
        Err(email_auth::AuthError::DestinationMismatch { .. }) => {
            return Err(PipeError::new(
                EX_NOPERM,
                format!(
                    "SASL user '{sasl_user}' not authorized to create aliases for '{recipient}'"
                ),
            ));
        }
    }

    // Parse the e-mail.
    let request = email_format::parse_alias_request(&email_bytes)
        .map_err(|e| PipeError::new(EX_DATAERR, format!("invalid alias request e-mail: {e}")))?;

    // Validate alias name.
    let alias = validate_alias_name(&request.alias_name)
        .map_err(|e| PipeError::new(EX_DATAERR, format!("invalid alias name: {e}")))?;

    // Destination is the SASL user (pipe restricts to self-delivery).
    let destination = sasl_user;

    // Extract domain from recipient address.
    let domain = recipient.rsplit('@').next().unwrap_or(recipient);

    // Stage 1: check external alias maps.
    if postfix::alias_exists_in_external_maps(&alias, &config.alias_file(), config.base_path())
        .map_err(|e| PipeError::new(EX_TEMPFAIL, format!("postfix query failed: {e}")))?
    {
        return Err(PipeError::new(
            EX_DATAERR,
            format!("alias '{alias}' already exists in an external Postfix alias file"),
        ));
    }

    // Build sync components.
    let engine = build_engine(config);
    let tls_state =
        Arc::new(RwLock::new(load_tls_state(config).map_err(|e| {
            PipeError::new(EX_TEMPFAIL, format!("TLS setup failed: {e}"))
        })?));
    let peer_transport = build_peer_transport(config, tls_state);
    let app_transport = AppTransport::new(&peer_transport);

    let alias_clone = alias.clone();
    let dest_clone = destination.to_string();
    let desc_clone = request.description.clone();

    match sync_with_retries(&engine, &app_transport, move |current| {
        prepare_add(current, &alias_clone, &dest_clone, &desc_clone)
    }) {
        Ok(_outcome) => {
            // Send confirmation e-mail.
            let confirmation =
                email_format::compose_confirmation(&alias, domain, &request.description);
            if let Err(e) = postfix::send_mail(&confirmation) {
                log::error!("failed to send confirmation e-mail: {e}");
                // Don't fail the whole operation — alias was created.
            }
            Ok(PipeOutcome::Success)
        }
        Err(SyncError::Transport(_)) => {
            // Peer unreachable after retries: send error e-mail, exit 0.
            let error_msg = "The peer server is currently unreachable. \
                             Your alias was NOT created. Please try again later.";
            let error_email =
                email_format::compose_error(sender, domain, error_msg, Some(&email_bytes));
            if let Err(e) = postfix::send_mail(&error_email) {
                log::error!("failed to send error e-mail: {e}");
            }
            Ok(PipeOutcome::ErrorEmailed)
        }
        Err(SyncError::Mismatch) => Err(PipeError::new(
            EX_UNAVAILABLE,
            "alias files have diverged between servers; manual resolution required",
        )),
        Err(SyncError::PrepareFailed(e)) => {
            Err(PipeError::new(EX_DATAERR, format!("conflict: {e}")))
        }
        Err(e) => Err(PipeError::new(EX_SOFTWARE, format!("sync error: {e}"))),
    }
}

/// Handle the `status` subcommand.
pub fn handle_status(config: &Config) -> Result<bool> {
    let mut all_ok = true;

    // Config check.
    println!("Configuration: ok ({})", config.config_dir().display());

    // Certificate check.
    let config_dir = config.config_dir();
    let key_path = config_dir.join(SERVER_KEY);
    let cert_path = config_dir.join(SERVER_CERT);
    let peer_path = config_dir.join(PEER_CERT);

    if key_path.exists() && cert_path.exists() {
        println!("Server certificate: ok");
    } else {
        println!("Server certificate: MISSING");
        all_ok = false;
    }

    if peer_path.exists() {
        println!("Peer certificate: ok");
    } else {
        println!("Peer certificate: MISSING (degraded mode)");
        all_ok = false;
    }

    // Alias file check.
    let alias_path = config.alias_file();
    match fs::read_to_string(&alias_path) {
        Ok(content) => {
            let (parsed, _warnings) = alias_file::parse(&content);
            let normalized = parsed.serialize();
            let fp = alias_file::fingerprint(normalized.as_bytes());
            // Truncate fingerprint to 8 hex chars for display.
            let fp_short = &fp[..std::cmp::min(8, fp.len())];
            println!(
                "Alias file: {} aliases, fingerprint {}",
                parsed.alias_count(),
                fp_short
            );
        }
        Err(e) => {
            println!("Alias file: ERROR ({})", e);
            all_ok = false;
        }
    }

    // Peer check.
    match load_tls_state(config) {
        Ok(tls_state) => {
            let tls_state = Arc::new(RwLock::new(tls_state));
            let peer_transport = build_peer_transport(config, tls_state);

            let status_msg = WireMessage::StatusRequest;
            let wire_bytes = serde_json::to_vec(&status_msg)
                .with_context(|| "failed to encode status request")?;

            let start = Instant::now();
            match peer_transport.exchange(&wire_bytes) {
                Ok(response_bytes) => {
                    let rtt = start.elapsed();
                    match serde_json::from_slice::<WireMessage>(&response_bytes) {
                        Ok(WireMessage::StatusResponse {
                            fingerprint,
                            alias_count,
                        }) => {
                            let fp_short = &fingerprint[..std::cmp::min(8, fingerprint.len())];
                            println!(
                                "Peer: ok ({} aliases, fingerprint {}, {:.0}ms RTT)",
                                alias_count,
                                fp_short,
                                rtt.as_secs_f64() * 1000.0
                            );

                            // Compare fingerprints.
                            if let Ok(content) = fs::read_to_string(&alias_path) {
                                let (parsed, _) = alias_file::parse(&content);
                                let local_fp =
                                    alias_file::fingerprint(parsed.serialize().as_bytes());
                                if local_fp == fingerprint {
                                    println!("Consistency: ok (fingerprints match)");
                                } else {
                                    println!(
                                        "Consistency: MISMATCH (local {} vs peer {})",
                                        &local_fp[..std::cmp::min(8, local_fp.len())],
                                        fp_short
                                    );
                                    all_ok = false;
                                }
                            }
                        }
                        Ok(other) => {
                            println!("Peer: unexpected response ({:?})", other);
                            all_ok = false;
                        }
                        Err(e) => {
                            println!("Peer: invalid response ({})", e);
                            all_ok = false;
                        }
                    }
                }
                Err(e) => {
                    println!("Peer: unreachable ({})", e);
                    all_ok = false;
                }
            }
        }
        Err(e) => {
            println!("Peer: cannot check (TLS setup failed: {})", e);
            all_ok = false;
        }
    }

    Ok(all_ok)
}

/// Handle the `daemon` subcommand.
pub fn handle_daemon(config: &Config) -> Result<()> {
    // Write PID file.
    let pid_file = config.server_pid_file();
    fs::write(&pid_file, format!("{}", std::process::id()))
        .with_context(|| format!("failed to write PID file {}", pid_file.display()))?;

    log::info!("starting daemon, PID file {}", pid_file.display());

    // Load initial TLS state.
    let tls_state = Arc::new(RwLock::new(load_tls_state(config)?));

    // Build engine components (shared across threads via Arc).
    let storage = AliasStorage::new(config.alias_file());
    let txn_store = FileTransactionStore::new(config.var_lib_dir());
    let lock = FileSyncLock::new(config.sync_lock_file());
    // Separate txn_store for the recovery thread's pre-check.
    let recovery_txn_store = Arc::new(FileTransactionStore::new(config.var_lib_dir()));
    let engine = Arc::new(SyncEngine::new(storage, txn_store, lock));

    // Shutdown signal.
    let shutdown = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&shutdown))
        .with_context(|| "failed to register SIGTERM handler")?;
    signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&shutdown))
        .with_context(|| "failed to register SIGINT handler")?;

    // Spawn listener thread.
    let listener_shutdown = Arc::clone(&shutdown);
    let listener_tls = Arc::clone(&tls_state);
    let listener_engine = Arc::clone(&engine);
    let listen_addr: SocketAddr = format!("0.0.0.0:{}", config.listen_port)
        .parse()
        .with_context(|| "invalid listen address")?;
    let alias_file_path = config.alias_file();

    let listener_handle = thread::Builder::new()
        .name("listener".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_listener(
                    listen_addr,
                    listener_tls,
                    listener_engine,
                    alias_file_path,
                    listener_shutdown,
                )
            }));
            match result {
                Ok(Ok(())) => log::info!("listener thread exiting cleanly"),
                Ok(Err(e)) => log::error!("listener thread error: {e}"),
                Err(_) => log::error!("listener thread panicked"),
            }
        })
        .with_context(|| "failed to spawn listener thread")?;

    // Spawn recovery thread.
    let recovery_shutdown = Arc::clone(&shutdown);
    let recovery_engine = Arc::clone(&engine);
    let recovery_tls = Arc::clone(&tls_state);
    let recovery_peer_address = config.peer_address.clone();

    let recovery_handle = thread::Builder::new()
        .name("recovery".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_recovery(
                    recovery_engine,
                    recovery_txn_store,
                    recovery_tls,
                    recovery_peer_address,
                    recovery_shutdown,
                )
            }));
            match result {
                Ok(()) => log::info!("recovery thread exiting cleanly"),
                Err(_) => log::error!("recovery thread panicked"),
            }
        })
        .with_context(|| "failed to spawn recovery thread")?;

    // Spawn cert-watch thread.
    let certwatch_shutdown = Arc::clone(&shutdown);
    let certwatch_tls = Arc::clone(&tls_state);
    let certwatch_base_path = config.base_path().to_path_buf();

    let certwatch_handle = thread::Builder::new()
        .name("cert-watch".into())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut watcher = CertWatcher::new(&certwatch_base_path, certwatch_tls);
                watcher.run(&certwatch_shutdown);
            }));
            match result {
                Ok(()) => log::info!("cert-watch thread exiting cleanly"),
                Err(_) => log::error!("cert-watch thread panicked"),
            }
        })
        .with_context(|| "failed to spawn cert-watch thread")?;

    log::info!("daemon running, listening on port {}", config.listen_port);

    // Park main thread: wait for shutdown signal.
    while !shutdown.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_secs(1));
    }

    log::info!("shutdown signal received, waiting for threads");

    // Join threads (with timeout logging).
    if listener_handle.join().is_err() {
        log::error!("listener thread join failed");
    }
    if recovery_handle.join().is_err() {
        log::error!("recovery thread join failed");
    }
    if certwatch_handle.join().is_err() {
        log::error!("cert-watch thread join failed");
    }

    // Remove PID file.
    if let Err(e) = fs::remove_file(&pid_file) {
        log::warn!("failed to remove PID file: {e}");
    }

    log::info!("daemon shut down cleanly");
    Ok(())
}

// ── Daemon thread functions ─────────────────────────────────────────

/// Listener thread: accepts inbound connections and dispatches by message type.
fn run_listener(
    addr: SocketAddr,
    tls_state: Arc<RwLock<TlsState>>,
    engine: Arc<AppEngine>,
    alias_file_path: PathBuf,
    shutdown: Arc<AtomicBool>,
) -> Result<()> {
    let listener = PeerListener::bind(addr, tls_state)
        .with_context(|| format!("failed to bind listener on {addr}"))?;

    log::info!("listener bound on {addr}");

    let handler = move |request_bytes: &[u8]| -> Vec<u8> {
        handle_inbound_message(request_bytes, &engine, &alias_file_path)
    };

    listener
        .run(&handler, &shutdown)
        .with_context(|| "listener run error")?;

    Ok(())
}

/// Handle an inbound message on the listener.
///
/// Dispatches by WireMessage type: sync requests go through the engine,
/// status requests read the alias file directly.
fn handle_inbound_message(
    request_bytes: &[u8],
    engine: &AppEngine,
    alias_file_path: &Path,
) -> Vec<u8> {
    let wire_msg: WireMessage = match serde_json::from_slice(request_bytes) {
        Ok(msg) => msg,
        Err(e) => {
            log::error!("failed to deserialize inbound message: {e}");
            let error_resp = WireMessage::SyncResponse {
                transaction_id: "unknown".to_string(),
                result: SyncResult::Error {
                    message: format!("deserialization error: {e}"),
                },
            };
            return serde_json::to_vec(&error_resp).unwrap_or_default();
        }
    };

    match wire_msg {
        WireMessage::SyncRequest {
            transaction_id,
            timestamp,
            expected_fingerprint,
            new_content,
        } => {
            log::info!(
                "received sync request, transaction {} at {}",
                transaction_id,
                timestamp
            );
            let sync_req = wire_to_sync_request(expected_fingerprint, new_content);
            let sync_resp = engine.handle_request(&sync_req);
            let result = sync_response_to_result(&sync_resp);
            log::info!("responding to transaction {}: {:?}", transaction_id, result);
            let wire_resp = WireMessage::SyncResponse {
                transaction_id,
                result,
            };
            serde_json::to_vec(&wire_resp).unwrap_or_default()
        }
        WireMessage::StatusRequest => {
            let resp = build_status_response(alias_file_path);
            serde_json::to_vec(&resp).unwrap_or_default()
        }
        other => {
            log::warn!("unexpected inbound message type: {:?}", other);
            let error_resp = WireMessage::SyncResponse {
                transaction_id: "unknown".to_string(),
                result: SyncResult::Error {
                    message: "unexpected message type".to_string(),
                },
            };
            serde_json::to_vec(&error_resp).unwrap_or_default()
        }
    }
}

/// Build a status response from the alias file.
fn build_status_response(alias_file_path: &Path) -> WireMessage {
    match fs::read_to_string(alias_file_path) {
        Ok(content) => {
            let (parsed, _warnings) = alias_file::parse(&content);
            let normalized = parsed.serialize();
            let fp = alias_file::fingerprint(normalized.as_bytes());
            WireMessage::StatusResponse {
                fingerprint: fp,
                alias_count: parsed.alias_count(),
            }
        }
        Err(e) => {
            log::error!("failed to read alias file for status: {e}");
            WireMessage::SyncResponse {
                transaction_id: "unknown".to_string(),
                result: SyncResult::Error {
                    message: format!("failed to read alias file: {e}"),
                },
            }
        }
    }
}

/// Recovery thread: periodically attempts to recover orphaned transaction files.
///
/// `engine.recover()` internally calls `list_stale()` and resends.
/// We just call it on a timer and handle the outcome.
fn run_recovery(
    engine: Arc<AppEngine>,
    txn_store: Arc<FileTransactionStore>,
    tls_state: Arc<RwLock<TlsState>>,
    peer_address: String,
    shutdown: Arc<AtomicBool>,
) {
    let mut interval = INITIAL_RETRY_INTERVAL;

    loop {
        // Sleep in 1-second chunks for shutdown responsiveness.
        let sleep_until = Instant::now() + interval;
        while Instant::now() < sleep_until {
            if shutdown.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }

        if shutdown.load(Ordering::Relaxed) {
            return;
        }

        // Quick check: are there any stale files to recover?
        let has_stale = match txn_store.list_stale() {
            Ok(ids) => !ids.is_empty(),
            Err(e) => {
                log::error!("recovery: failed to list stale transactions: {e}");
                continue;
            }
        };

        if !has_stale {
            interval = INITIAL_RETRY_INTERVAL;
            continue;
        }

        log::info!("recovery: found stale transaction(s), attempting recovery");

        // Build transport for this recovery attempt.
        let peer_transport = PeerTransport::new(
            peer_address.clone(),
            Arc::clone(&tls_state),
            Timeouts {
                connect: CONNECT_TIMEOUT,
                handshake: CONNECT_TIMEOUT,
                request: REQUEST_TIMEOUT,
            },
        );
        let app_transport = AppTransport::new(&peer_transport);

        match engine.recover(&app_transport) {
            Ok(actions) => {
                log::info!("recovery: completed {} action(s)", actions.len());
                interval = INITIAL_RETRY_INTERVAL;
            }
            Err(SyncError::Transport(e)) => {
                log::warn!("recovery: peer unreachable: {e}");
                interval = std::cmp::min(interval * 2, MAX_RETRY_INTERVAL);
            }
            Err(SyncError::Mismatch) => {
                log::error!(
                    "recovery: CRITICAL — alias files have diverged; manual resolution required"
                );
                // Don't spin on mismatch.
                interval = INITIAL_RETRY_INTERVAL;
            }
            Err(e) => {
                log::error!("recovery: error: {e}");
                interval = INITIAL_RETRY_INTERVAL;
            }
        }
    }
}

// ── Tests ───────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "application_tests.rs"]
mod tests;
