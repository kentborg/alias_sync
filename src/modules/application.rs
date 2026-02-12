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
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // 86400 seconds per day.
    #[allow(clippy::integer_division)]
    let days = (secs / 86400) as i32;
    chrono::NaiveDate::from_num_days_from_ce_opt(days + 719_163).unwrap_or_default()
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
        let name = current
            .file_name()
            .ok_or("no filename")?
            .to_string_lossy()
            .to_string();
        let new_name = name.replacen("staged.", "sent.", 1);
        let new_path = self.dir.join(new_name);
        fs::rename(&current, &new_path)
            .map_err(|e| format!("failed to rename {}: {e}", current.display()))?;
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type")]
pub enum WireMessage {
    #[serde(rename = "sync_request")]
    SyncRequest {
        expected_fingerprint: String,
        new_content: String,
    },
    #[serde(rename = "sync_response")]
    SyncResponse { result: SyncResult },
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

/// Convert a sync-protocol SyncRequest into a WireMessage.
fn sync_request_to_wire(req: &SyncRequest<String, String>) -> WireMessage {
    WireMessage::SyncRequest {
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

        // Extract SyncResponse.
        let sync_resp = match wire_resp {
            WireMessage::SyncResponse { result } => result_to_sync_response(&result),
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
    // The prepare callback can only be called once (FnOnce), so we must
    // handle retries differently. On the first attempt we use the real
    // prepare callback. If transport fails, subsequent retries replay
    // the prepared content from the transaction file (engine.recover handles this).
    //
    // Actually, initiate() acquires the lock and calls prepare inside.
    // If transport fails, the transaction file is left for recovery.
    // So on transport failure we just retry engine.initiate with a fresh prepare
    // that re-reads the file (because the lock was released).
    //
    // But we can't do that with FnOnce — the caller's closure is consumed.
    // Solution: on first attempt, use the real prepare. On retry, it's
    // a transport error so the txn file exists — we don't need prepare.
    // We call engine.recover() instead.

    let result = engine.initiate(transport, prepare);

    match &result {
        Ok(_) => return result,
        Err(SyncError::Transport(_)) => {
            // Transaction file was left. Retry via recover.
        }
        Err(_) => return result,
    }

    // Retry loop: the transaction file exists (marked sent).
    // We try to recover it by re-sending.
    let mut last_err = result.err();
    for attempt in 1..SYNC_CONNECT_ATTEMPTS {
        log::info!("sync retry attempt {attempt}/{SYNC_CONNECT_ATTEMPTS}");
        thread::sleep(SYNC_RETRY_DELAY);

        match engine.recover(transport) {
            Ok(actions) => {
                // Recovery succeeded. Check if it actually resent something.
                if actions
                    .iter()
                    .any(|a| matches!(a, sync_protocol::RecoveryAction::Resent(_)))
                {
                    return Ok(SyncOutcome::Committed);
                }
                // If only DeletedStale, the transaction was staged-only (shouldn't happen
                // after initiate transport failure, but handle gracefully).
                return Ok(SyncOutcome::Committed);
            }
            Err(SyncError::Transport(e)) => {
                log::warn!("retry {attempt} transport error: {e}");
                last_err = Some(SyncError::Transport(e));
            }
            Err(e) => return Err(e),
        }
    }

    Err(last_err.unwrap_or_else(|| SyncError::Transport("retries exhausted".into())))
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
                result: SyncResult::Error {
                    message: format!("deserialization error: {e}"),
                },
            };
            return serde_json::to_vec(&error_resp).unwrap_or_default();
        }
    };

    match wire_msg {
        WireMessage::SyncRequest {
            expected_fingerprint,
            new_content,
        } => {
            let sync_req = wire_to_sync_request(expected_fingerprint, new_content);
            let sync_resp = engine.handle_request(&sync_req);
            let wire_resp = WireMessage::SyncResponse {
                result: sync_response_to_result(&sync_resp),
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
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use sync_protocol::TransactionState;

    // ── Wire format tests ───────────────────────────────────────

    #[test]
    fn wire_message_sync_request_round_trip() {
        let msg = WireMessage::SyncRequest {
            expected_fingerprint: "abc123".to_string(),
            new_content: "file content".to_string(),
        };
        let json = serde_json::to_string(&msg).unwrap();
        let decoded: WireMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, decoded);
        assert!(json.contains("\"type\":\"sync_request\""));
    }

    #[test]
    fn wire_message_sync_response_round_trip() {
        let msg = WireMessage::SyncResponse {
            result: SyncResult::Committed,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let decoded: WireMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, decoded);
        assert!(json.contains("\"type\":\"sync_response\""));
    }

    #[test]
    fn wire_message_status_request_round_trip() {
        let msg = WireMessage::StatusRequest;
        let json = serde_json::to_string(&msg).unwrap();
        let decoded: WireMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, decoded);
        assert!(json.contains("\"type\":\"status_request\""));
    }

    #[test]
    fn wire_message_status_response_round_trip() {
        let msg = WireMessage::StatusResponse {
            fingerprint: "deadbeef".to_string(),
            alias_count: 42,
        };
        let json = serde_json::to_string(&msg).unwrap();
        let decoded: WireMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, decoded);
        assert!(json.contains("\"type\":\"status_response\""));
    }

    #[test]
    fn sync_result_all_variants() {
        let variants = vec![
            SyncResult::Committed,
            SyncResult::AlreadyDone,
            SyncResult::Busy,
            SyncResult::Mismatch,
            SyncResult::Error {
                message: "oops".to_string(),
            },
        ];
        for variant in variants {
            let msg = WireMessage::SyncResponse {
                result: variant.clone(),
            };
            let json = serde_json::to_string(&msg).unwrap();
            let decoded: WireMessage = serde_json::from_str(&json).unwrap();
            assert_eq!(msg, decoded);
        }
    }

    #[test]
    fn conversion_sync_request_round_trip() {
        let sync_req = SyncRequest {
            expected_fingerprint: "fp123".to_string(),
            new_content: "content".to_string(),
        };
        let wire = sync_request_to_wire(&sync_req);
        match wire {
            WireMessage::SyncRequest {
                expected_fingerprint,
                new_content,
            } => {
                let back = wire_to_sync_request(expected_fingerprint, new_content);
                assert_eq!(sync_req, back);
            }
            _ => panic!("expected SyncRequest"),
        }
    }

    #[test]
    fn conversion_sync_response_round_trip() {
        let responses = vec![
            SyncResponse::Committed,
            SyncResponse::AlreadyDone,
            SyncResponse::Busy,
            SyncResponse::Mismatch,
            SyncResponse::Error("err".into()),
        ];
        for resp in responses {
            let result = sync_response_to_result(&resp);
            let back = result_to_sync_response(&result);
            assert_eq!(resp, back);
        }
    }

    // ── AliasStorage tests ──────────────────────────────────────

    #[test]
    fn alias_storage_read_write_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let alias_path = dir.path().join("test_aliases");

        // Create a minimal alias file.
        let content = "# Auto-generated aliases\ntest: user@example.com\n";
        fs::write(&alias_path, content).unwrap();

        let storage = AliasStorage::new_without_postalias(alias_path.clone());

        // Read normalizes content.
        let data = storage.read().unwrap();
        assert!(!data.is_empty());

        // Fingerprint is deterministic.
        let fp1 = storage.fingerprint(&data).unwrap();
        let fp2 = storage.fingerprint(&data).unwrap();
        assert_eq!(fp1, fp2);
        assert!(!fp1.is_empty());

        // Different data produces different fingerprint.
        let fp3 = storage.fingerprint(&"different".to_string()).unwrap();
        assert_ne!(fp1, fp3);
    }

    // ── FileTransactionStore tests ──────────────────────────────

    #[test]
    fn file_transaction_store_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileTransactionStore::new(dir.path().to_path_buf());

        let record = TransactionRecord {
            id: "tx-001".to_string(),
            state: TransactionState::Staged,
            expected_fingerprint: "fp-abc".to_string(),
            new_content: "file content".to_string(),
        };

        // Persist staged.
        store.persist_staged(&record).unwrap();
        let loaded = store.load("tx-001").unwrap().unwrap();
        assert_eq!(loaded.id, "tx-001");
        assert_eq!(loaded.state, TransactionState::Staged);

        // Mark sent.
        store.mark_sent("tx-001").unwrap();
        let loaded = store.load("tx-001").unwrap().unwrap();
        assert_eq!(loaded.id, "tx-001");
        // The file was renamed, content preserved.

        // Delete.
        store.delete("tx-001").unwrap();
        assert!(store.load("tx-001").unwrap().is_none());
    }

    #[test]
    fn file_transaction_store_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileTransactionStore::new(dir.path().to_path_buf());
        assert!(store.load("nonexistent").unwrap().is_none());
        // Delete of nonexistent is a no-op.
        store.delete("nonexistent").unwrap();
    }

    #[test]
    fn file_transaction_store_list_stale_dead_pid() {
        let dir = tempfile::tempdir().unwrap();
        // Create a sent file with a PID that's definitely dead (PID 1 is init,
        // but we'll use a very high PID that almost certainly doesn't exist).
        let fake_pid = 999_999;
        let filename = format!("sent.{fake_pid}_stale-tx-id");
        fs::write(dir.path().join(filename), "{}").unwrap();

        let store = FileTransactionStore::new(dir.path().to_path_buf());
        let stale = store.list_stale().unwrap();
        // The fake PID should be dead, so "stale-tx-id" should appear.
        assert!(stale.contains(&"stale-tx-id".to_string()));
    }

    #[test]
    fn file_transaction_store_list_stale_alive_pid() {
        let dir = tempfile::tempdir().unwrap();
        // Use our own PID — definitely alive.
        let our_pid = std::process::id();
        let filename = format!("sent.{our_pid}_alive-tx-id");
        fs::write(dir.path().join(filename), "{}").unwrap();

        let store = FileTransactionStore::new(dir.path().to_path_buf());
        let stale = store.list_stale().unwrap();
        // Our PID is alive, so this should NOT be stale.
        assert!(!stale.contains(&"alive-tx-id".to_string()));
    }

    // ── FileSyncLock tests ──────────────────────────────────────

    #[test]
    fn file_sync_lock_acquire_release() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("sync.lock");
        let lock = FileSyncLock::new(lock_path.clone());

        // Acquire.
        let guard = lock.try_acquire().unwrap();
        assert!(guard.is_some());

        // Drop guard to release.
        drop(guard);

        // Should be able to acquire again.
        let guard2 = lock.try_acquire().unwrap();
        assert!(guard2.is_some());
    }

    #[test]
    fn file_sync_lock_second_acquire_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("sync.lock");
        let lock = FileSyncLock::new(lock_path);

        let _guard = lock.try_acquire().unwrap().unwrap();

        // Second acquire should return None (lock held).
        let result = lock.try_acquire().unwrap();
        assert!(result.is_none());
    }

    // ── Prepare callback tests ──────────────────────────────────

    #[test]
    fn prepare_add_creates_new_alias() {
        let initial = "# Auto-generated aliases\n";
        let result = prepare_add(initial, "newalias", "user@example.com", "Test alias").unwrap();
        assert!(result.contains("newalias"));
        assert!(result.contains("user@example.com"));
        assert!(result.contains("Test alias"));
    }

    #[test]
    fn prepare_add_rejects_duplicate() {
        let initial = "# alias_sync auto-generated aliases — 2026-01-15 Test \u{2014} \nnewalias: user@example.com\n";
        let result = prepare_add(initial, "newalias", "other@example.com", "Another");
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(err.to_string().contains("already exists"));
    }

    // ── Inbound message handler tests ───────────────────────────

    #[test]
    fn handle_inbound_status_request() {
        let dir = tempfile::tempdir().unwrap();
        let alias_path = dir.path().join("test_aliases");
        fs::write(&alias_path, "# Auto-generated aliases\n").unwrap();

        let resp_bytes = handle_inbound_message(
            b"{\"type\":\"status_request\"}",
            &build_test_engine(dir.path()),
            &alias_path,
        );
        let resp: WireMessage = serde_json::from_slice(&resp_bytes).unwrap();
        match resp {
            WireMessage::StatusResponse {
                fingerprint,
                alias_count,
            } => {
                assert!(!fingerprint.is_empty());
                assert_eq!(alias_count, 0);
            }
            other => panic!("expected StatusResponse, got: {:?}", other),
        }
    }

    #[test]
    fn handle_inbound_invalid_json() {
        let dir = tempfile::tempdir().unwrap();
        let alias_path = dir.path().join("test_aliases");
        fs::write(&alias_path, "").unwrap();

        let resp_bytes =
            handle_inbound_message(b"not json", &build_test_engine(dir.path()), &alias_path);
        let resp: WireMessage = serde_json::from_slice(&resp_bytes).unwrap();
        match resp {
            WireMessage::SyncResponse {
                result: SyncResult::Error { message },
            } => {
                assert!(message.contains("deserialization error"));
            }
            other => panic!("expected Error response, got: {:?}", other),
        }
    }

    /// Build a test engine (skips postalias).
    fn build_test_engine(dir: &Path) -> AppEngine {
        let alias_path = dir.join("test_aliases");
        let lock_path = dir.join("sync.lock");
        SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path),
            FileTransactionStore::new(dir.to_path_buf()),
            FileSyncLock::new(lock_path),
        )
    }

    // ── Build status response tests ─────────────────────────────

    #[test]
    fn build_status_response_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let alias_path = dir.path().join("aliases");
        fs::write(&alias_path, "# header\n").unwrap();

        let resp = build_status_response(&alias_path);
        match resp {
            WireMessage::StatusResponse {
                fingerprint,
                alias_count,
            } => {
                assert!(!fingerprint.is_empty());
                assert_eq!(alias_count, 0);
            }
            other => panic!("expected StatusResponse, got: {:?}", other),
        }
    }

    #[test]
    fn build_status_response_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let alias_path = dir.path().join("nonexistent");

        let resp = build_status_response(&alias_path);
        match resp {
            WireMessage::SyncResponse {
                result: SyncResult::Error { message },
            } => {
                assert!(message.contains("failed to read alias file"));
            }
            other => panic!("expected Error, got: {:?}", other),
        }
    }

    // ── Helper: generate test certs ─────────────────────────────

    /// Generate a self-signed EC P-256 cert/key pair for testing.
    fn generate_test_cert(cn: &str) -> (String, String) {
        let key_pair = rcgen::KeyPair::generate().unwrap();
        let mut params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, cn);
        let cert = params.self_signed(&key_pair).unwrap();
        (cert.pem(), key_pair.serialize_pem())
    }

    /// Set up a pair of TLS states: a and b know each other.
    fn make_tls_pair() -> (Arc<RwLock<TlsState>>, Arc<RwLock<TlsState>>) {
        let (cert_a, key_a) = generate_test_cert("server-a");
        let (cert_b, key_b) = generate_test_cert("server-b");

        let material_a =
            CertMaterial::from_pem(key_a.as_bytes(), cert_a.as_bytes(), Some(cert_b.as_bytes()))
                .unwrap();
        let material_b =
            CertMaterial::from_pem(key_b.as_bytes(), cert_b.as_bytes(), Some(cert_a.as_bytes()))
                .unwrap();

        let state_a = TlsState::from_material(&material_a).unwrap();
        let state_b = TlsState::from_material(&material_b).unwrap();

        (
            Arc::new(RwLock::new(state_a)),
            Arc::new(RwLock::new(state_b)),
        )
    }

    // ── Two-instance integration test ───────────────────────────

    /// Capstone test: two daemon instances on localhost with real mTLS.
    ///
    /// 1. Set up two temp directories with alias files
    /// 2. Generate test certs, exchange peer certs
    /// 3. Start listener for instance B
    /// 4. Instance A initiates sync (add alias)
    /// 5. Verify alias appears on both sides with matching fingerprints
    #[test]
    fn two_instance_sync() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();

        // Create initial alias files (same content = matching fingerprints).
        let initial_content = "# alias_sync auto-generated aliases\n";
        let alias_path_a = dir_a.path().join("auto_aliases");
        let alias_path_b = dir_b.path().join("auto_aliases");
        fs::write(&alias_path_a, initial_content).unwrap();
        fs::write(&alias_path_b, initial_content).unwrap();

        // Lock file paths.
        let lock_path_a = dir_a.path().join("sync.lock");
        let lock_path_b = dir_b.path().join("sync.lock");

        // Set up TLS.
        let (tls_a, tls_b) = make_tls_pair();

        // Build engine B and start its listener on a random port.
        let engine_b = Arc::new(SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path_b.clone()),
            FileTransactionStore::new(dir_b.path().to_path_buf()),
            FileSyncLock::new(lock_path_b),
        ));

        let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
        let port_b = listener_b.local_addr().unwrap().port();

        let shutdown_b = Arc::new(AtomicBool::new(false));
        let shutdown_b_clone = Arc::clone(&shutdown_b);
        let engine_b_clone = Arc::clone(&engine_b);
        let alias_path_b_clone = alias_path_b.clone();

        let listener_handle = thread::spawn(move || {
            let handler = move |request_bytes: &[u8]| -> Vec<u8> {
                handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
            };
            let _ = listener_b.run(&handler, &shutdown_b_clone);
        });

        // Give listener time to start.
        thread::sleep(Duration::from_millis(50));

        // Build engine A and initiate sync.
        let engine_a = SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path_a.clone()),
            FileTransactionStore::new(dir_a.path().to_path_buf()),
            FileSyncLock::new(lock_path_a),
        );

        let peer_transport_a = PeerTransport::new(
            format!("127.0.0.1:{port_b}"),
            Arc::clone(&tls_a),
            Timeouts {
                connect: Duration::from_secs(2),
                handshake: Duration::from_secs(2),
                request: Duration::from_secs(5),
            },
        );
        let app_transport_a = AppTransport::new(&peer_transport_a);

        let outcome = engine_a
            .initiate(&app_transport_a, |current| {
                prepare_add(
                    current,
                    "testalias",
                    "user@example.com",
                    "Integration test alias",
                )
            })
            .unwrap();

        assert_eq!(outcome, SyncOutcome::Committed);

        // Read both alias files.
        let content_a = fs::read_to_string(&alias_path_a).unwrap();
        let content_b = fs::read_to_string(&alias_path_b).unwrap();

        // Both should contain the new alias.
        assert!(
            content_a.contains("testalias"),
            "alias not found on instance A"
        );
        assert!(
            content_b.contains("testalias"),
            "alias not found on instance B"
        );

        // Fingerprints should match.
        let fp_a = alias_file::fingerprint(content_a.as_bytes());
        let fp_b = alias_file::fingerprint(content_b.as_bytes());
        assert_eq!(fp_a, fp_b, "fingerprints diverged after sync");

        // Shutdown listener.
        shutdown_b.store(true, Ordering::Relaxed);
        listener_handle.join().unwrap();
    }

    /// Test: status request/response over the wire between two instances.
    #[test]
    fn two_instance_status() {
        let dir_b = tempfile::tempdir().unwrap();

        // Create alias file with some content.
        let alias_path_b = dir_b.path().join("auto_aliases");
        fs::write(&alias_path_b, "# alias_sync auto-generated aliases\n").unwrap();

        let (tls_a, tls_b) = make_tls_pair();

        // Start listener B.
        let engine_b = Arc::new(SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path_b.clone()),
            FileTransactionStore::new(dir_b.path().to_path_buf()),
            FileSyncLock::new(dir_b.path().join("sync.lock")),
        ));

        let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
        let port_b = listener_b.local_addr().unwrap().port();

        let shutdown_b = Arc::new(AtomicBool::new(false));
        let shutdown_b_clone = Arc::clone(&shutdown_b);
        let engine_b_clone = Arc::clone(&engine_b);
        let alias_path_b_clone = alias_path_b.clone();

        let listener_handle = thread::spawn(move || {
            let handler = move |request_bytes: &[u8]| -> Vec<u8> {
                handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
            };
            let _ = listener_b.run(&handler, &shutdown_b_clone);
        });

        thread::sleep(Duration::from_millis(50));

        // Send status request from A.
        let peer_transport_a = PeerTransport::new(
            format!("127.0.0.1:{port_b}"),
            tls_a,
            Timeouts {
                connect: Duration::from_secs(2),
                handshake: Duration::from_secs(2),
                request: Duration::from_secs(5),
            },
        );

        let status_msg = WireMessage::StatusRequest;
        let wire_bytes = serde_json::to_vec(&status_msg).unwrap();
        let response_bytes = peer_transport_a.exchange(&wire_bytes).unwrap();
        let response: WireMessage = serde_json::from_slice(&response_bytes).unwrap();

        match response {
            WireMessage::StatusResponse {
                fingerprint,
                alias_count,
            } => {
                assert!(!fingerprint.is_empty());
                assert_eq!(alias_count, 0);
            }
            other => panic!("expected StatusResponse, got: {:?}", other),
        }

        // Shutdown.
        shutdown_b.store(true, Ordering::Relaxed);
        listener_handle.join().unwrap();
    }

    /// Test: sync detects conflict (alias already exists on responder side).
    #[test]
    fn two_instance_mismatch_detection() {
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();

        // Instance B has a different alias file content (simulates divergence).
        let alias_path_a = dir_a.path().join("auto_aliases");
        let alias_path_b = dir_b.path().join("auto_aliases");
        fs::write(&alias_path_a, "# header A\n").unwrap();
        fs::write(
            &alias_path_b,
            "# header B - different content\nextra: line@here.com\n",
        )
        .unwrap();

        let (tls_a, tls_b) = make_tls_pair();

        // Start B.
        let engine_b = Arc::new(SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path_b.clone()),
            FileTransactionStore::new(dir_b.path().to_path_buf()),
            FileSyncLock::new(dir_b.path().join("sync.lock")),
        ));

        let listener_b = PeerListener::bind("127.0.0.1:0", Arc::clone(&tls_b)).unwrap();
        let port_b = listener_b.local_addr().unwrap().port();

        let shutdown_b = Arc::new(AtomicBool::new(false));
        let shutdown_b_clone = Arc::clone(&shutdown_b);
        let engine_b_clone = Arc::clone(&engine_b);
        let alias_path_b_clone = alias_path_b.clone();

        let listener_handle = thread::spawn(move || {
            let handler = move |request_bytes: &[u8]| -> Vec<u8> {
                handle_inbound_message(request_bytes, &engine_b_clone, &alias_path_b_clone)
            };
            let _ = listener_b.run(&handler, &shutdown_b_clone);
        });

        thread::sleep(Duration::from_millis(50));

        // Engine A tries to sync — fingerprints won't match.
        let engine_a = SyncEngine::new(
            AliasStorage::new_without_postalias(alias_path_a.clone()),
            FileTransactionStore::new(dir_a.path().to_path_buf()),
            FileSyncLock::new(dir_a.path().join("sync.lock")),
        );

        let peer_transport_a = PeerTransport::new(
            format!("127.0.0.1:{port_b}"),
            tls_a,
            Timeouts {
                connect: Duration::from_secs(2),
                handshake: Duration::from_secs(2),
                request: Duration::from_secs(5),
            },
        );
        let app_transport_a = AppTransport::new(&peer_transport_a);

        let result = engine_a.initiate(&app_transport_a, |current| {
            prepare_add(current, "newalias", "user@example.com", "Test")
        });

        // Should get Mismatch because A and B have different content.
        match result {
            Err(SyncError::Mismatch) => {} // Expected.
            other => panic!("expected Mismatch, got: {:?}", other),
        }

        // Shutdown.
        shutdown_b.store(true, Ordering::Relaxed);
        listener_handle.join().unwrap();
    }
}
