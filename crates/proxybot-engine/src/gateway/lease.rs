//! Engine-owned Gateway backend exclusivity.
//!
//! Two advisory file locks arbitrate the single Gateway instance on this host:
//!
//! * a short-lived **transition gate** held for the whole `gateway start`
//!   operation (preflight, spawn and readiness wait) so concurrent start
//!   requests fail fast instead of racing; and
//! * a durable **backend lease** held by the running backend owner (the
//!   sing-box supervisor process, or the WireGuard runtime / daemon process)
//!   for its entire lifetime.
//!
//! Both locks use `flock(LOCK_EX | LOCK_NB)` on files under `/tmp` so a root
//! sing-box supervisor and an unprivileged WireGuard daemon on the same host
//! arbitrate the same lease even though their state directories differ. The
//! lease record contains only routing metadata (backend id, owner label, pid,
//! optional instance id and acquire timestamp) — never keys, tokens, peer
//! state, traffic or captured content.
//!
//! State-file checks in `preflight` remain advisory diagnostics; the
//! authoritative no-two-backends rule is enforced here with an atomic
//! non-blocking lock acquire that succeeds for at most one owner across
//! threads and processes. A crashed owner releases its `flock` automatically;
//! a stale record left in the file is ignored unless the lock is actually
//! held.

use crate::gateway::transport::TransportId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_LEASE_PATH: &str = "/tmp/proxybot-gateway-backend.lease";
const DEFAULT_TRANSITION_PATH: &str = "/tmp/proxybot-gateway-backend.transition";
const MAX_RECORD_BYTES: u64 = 4096;

/// Sanitized metadata for the owner of the durable backend lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaseRecord {
    pub backend: TransportId,
    /// Stable label such as `singbox-supervisor` or `wireguard-daemon`.
    pub owner: String,
    pub pid: u32,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub acquired_at_ms: i64,
}

impl LeaseRecord {
    pub fn new(backend: TransportId, owner: impl Into<String>) -> Self {
        Self {
            backend,
            owner: owner.into(),
            pid: std::process::id(),
            instance_id: None,
            acquired_at_ms: now_ms(),
        }
    }

    pub fn with_instance(mut self, instance_id: Option<String>) -> Self {
        self.instance_id = instance_id;
        self
    }
}

/// Non-destructive observation of the durable backend lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LeaseStatus {
    /// No process holds the lease (any record on disk is stale).
    Free,
    /// Another owner holds the lease; `record` is best-effort and may be
    /// absent when the holder has not finished writing or the file was
    /// cleared between probe steps.
    Held { record: Option<LeaseRecord> },
    /// The lease path could not be inspected. This must never be reported as
    /// `Free`/success by callers.
    Unavailable { reason: String },
}

impl LeaseStatus {
    pub fn is_free(&self) -> bool {
        matches!(self, Self::Free)
    }

    /// Backend of the current holder when its record is readable.
    pub fn held_backend(&self) -> Option<TransportId> {
        match self {
            Self::Held {
                record: Some(record),
            } => Some(record.backend),
            _ => None,
        }
    }
}

/// Failure to acquire either the durable lease or the transition gate.
#[derive(Debug)]
pub enum LeaseError {
    /// Another owner holds the lock. Any record present is sanitized metadata.
    Busy { holder: Option<LeaseRecord> },
    /// The lock file could not be created/opened or locked.
    Unavailable { reason: String },
}

impl fmt::Display for LeaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy {
                holder: Some(holder),
            } => {
                write!(
                    f,
                    "gateway backend lease is already held by {} (owner {}, pid {})",
                    holder.backend.as_str(),
                    holder.owner,
                    holder.pid
                )?;
                if let Some(instance) = holder.instance_id.as_deref() {
                    write!(f, " instance {instance}")?;
                }
                Ok(())
            }
            Self::Busy { holder: None } => write!(
                f,
                "gateway backend lease is already held by another owner (holder record unavailable)"
            ),
            Self::Unavailable { reason } => {
                write!(f, "gateway backend lease unavailable: {reason}")
            }
        }
    }
}

impl std::error::Error for LeaseError {}

/// RAII durable backend lease. Dropping it clears the advisory record and
/// releases the `flock` when the file is closed.
pub struct LeaseGuard {
    file: File,
    record: LeaseRecord,
}

impl fmt::Debug for LeaseGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LeaseGuard")
            .field("record", &self.record)
            .finish()
    }
}

impl LeaseGuard {
    pub fn record(&self) -> &LeaseRecord {
        &self.record
    }
}

impl Drop for LeaseGuard {
    fn drop(&mut self) {
        clear_file(&self.file);
    }
}

/// RAII transition gate held while a `gateway start` spawns and waits for its
/// backend owner. Dropping it releases the lock.
pub struct TransitionGuard {
    _file: File,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

pub fn lease_path() -> PathBuf {
    PathBuf::from(DEFAULT_LEASE_PATH)
}

pub fn transition_path() -> PathBuf {
    PathBuf::from(DEFAULT_TRANSITION_PATH)
}

fn ensure_parent(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

/// Open (optionally creating) the lock file with no symlink following and
/// world read/write permissions so the root supervisor and the unprivileged
/// WireGuard daemon can both use it. The record itself is not secret.
fn open_lock_file(path: &Path, create: bool) -> std::io::Result<Option<File>> {
    if create {
        ensure_parent(path)?;
    }
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(create)
        .mode(0o666)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if !create && error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "lease path is not a regular file",
        ));
    }
    // Files we create are subject to umask; widen them explicitly while we own
    // them. Failure for another user's file is checked against the mode below.
    let mode = metadata.permissions().mode() & 0o777;
    if mode != 0o666 {
        let _ = unsafe { libc::fchmod(file.as_raw_fd(), (mode | 0o666) as libc::mode_t) };
        let after = file
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o666)
            .unwrap_or(mode & 0o666);
        if after != 0o666 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!(
                    "lease file {} is not accessible to the root supervisor and the unprivileged WireGuard daemon (mode 0{:o}); remove stale lease files created by another user",
                    path.display(),
                    mode
                ),
            ));
        }
    }
    Ok(Some(file))
}

/// Try to take an exclusive non-blocking `flock`. `Ok(false)` means another
/// open file description already holds it.
fn try_flock(file: &File) -> std::io::Result<bool> {
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    let code = error.raw_os_error().unwrap_or(0);
    if code == libc::EWOULDBLOCK || code == libc::EAGAIN {
        Ok(false)
    } else {
        Err(error)
    }
}

fn read_record(file: &File) -> Option<LeaseRecord> {
    let mut clone = file.try_clone().ok()?;
    clone.seek(SeekFrom::Start(0)).ok()?;
    let mut bytes = Vec::new();
    clone.take(MAX_RECORD_BYTES).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// The owner writes its record immediately after acquiring the lock. A
/// contending process can observe the lock a few microseconds before that
/// write lands, so retry briefly instead of reporting an unknown holder.
fn read_record_patient(file: &File) -> Option<LeaseRecord> {
    for attempt in 0..10 {
        if let Some(record) = read_record(file) {
            return Some(record);
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    None
}

fn write_record(file: &File, record: &LeaseRecord) -> std::io::Result<()> {
    let mut clone = file.try_clone()?;
    clone.seek(SeekFrom::Start(0))?;
    clone.set_len(0)?;
    let bytes = serde_json::to_vec(record)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    clone.write_all(&bytes)?;
    clone.flush()?;
    Ok(())
}

fn clear_file(file: &File) {
    let mut clone = match file.try_clone() {
        Ok(clone) => clone,
        Err(_) => return,
    };
    let _ = clone.set_len(0);
    let _ = clone.seek(SeekFrom::Start(0));
}

fn acquire_file(path: &Path, create: bool) -> Result<File, LeaseError> {
    match open_lock_file(path, create) {
        Ok(Some(file)) => Ok(file),
        Ok(None) => Err(LeaseError::Unavailable {
            reason: format!("lock file {} does not exist", path.display()),
        }),
        Err(error) => Err(LeaseError::Unavailable {
            reason: format!("open {}: {error}", path.display()),
        }),
    }
}

/// Acquire the host-wide durable backend lease at the default path.
pub fn try_acquire(record: LeaseRecord) -> Result<LeaseGuard, LeaseError> {
    try_acquire_at(&lease_path(), record)
}

/// Acquire a durable backend lease at an explicit path (tests/tools). The
/// default lock path is what production backends use.
pub fn try_acquire_at(path: &Path, record: LeaseRecord) -> Result<LeaseGuard, LeaseError> {
    let file = acquire_file(path, true)?;
    match try_flock(&file) {
        Ok(true) => {
            if let Err(error) = write_record(&file, &record) {
                return Err(LeaseError::Unavailable {
                    reason: format!("write {}: {error}", path.display()),
                });
            }
            Ok(LeaseGuard { file, record })
        }
        Ok(false) => Err(LeaseError::Busy {
            holder: read_record_patient(&file),
        }),
        Err(error) => Err(LeaseError::Unavailable {
            reason: format!("lock {}: {error}", path.display()),
        }),
    }
}

/// Non-destructive `flock` probe of the default durable lease.
pub fn probe() -> LeaseStatus {
    probe_at(&lease_path())
}

/// Non-destructive `flock` probe at an explicit path. When the lock is free,
/// any leftover record is stale and ignored. When the path cannot be read the
/// result is `Unavailable`, never a fabricated `Free`.
pub fn probe_at(path: &Path) -> LeaseStatus {
    let file = match open_lock_file(path, false) {
        Ok(Some(file)) => file,
        Ok(None) => return LeaseStatus::Free,
        Err(error) => {
            return LeaseStatus::Unavailable {
                reason: format!("open {}: {error}", path.display()),
            }
        }
    };
    match try_flock(&file) {
        Ok(true) => {
            // Lock acquired only to observe; closing the file releases it.
            LeaseStatus::Free
        }
        Ok(false) => LeaseStatus::Held {
            record: read_record_patient(&file),
        },
        Err(error) => LeaseStatus::Unavailable {
            reason: format!("lock {}: {error}", path.display()),
        },
    }
}

/// Acquire the host-wide short-lived start transition gate.
pub fn acquire_transition() -> Result<TransitionGuard, LeaseError> {
    acquire_transition_at(&transition_path())
}

/// Acquire a transition gate at an explicit path.
pub fn acquire_transition_at(path: &Path) -> Result<TransitionGuard, LeaseError> {
    let file = acquire_file(path, true)?;
    match try_flock(&file) {
        Ok(true) => Ok(TransitionGuard { _file: file }),
        Ok(false) => Err(LeaseError::Busy {
            holder: read_record(&file),
        }),
        Err(error) => Err(LeaseError::Unavailable {
            reason: format!("lock {}: {error}", path.display()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Barrier};
    use std::thread;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "proxybot-gateway-lease-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ))
    }

    struct TempFiles(PathBuf);

    impl Drop for TempFiles {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn durable_lease_is_exclusive_and_released_on_drop() {
        let path = temp_path("durable");
        let _cleanup = TempFiles(path.clone());
        let first = try_acquire_at(
            &path,
            LeaseRecord::new(TransportId::SingBox, "singbox-supervisor")
                .with_instance(Some("gw-1".into())),
        )
        .expect("first lease");
        assert_eq!(first.record().backend, TransportId::SingBox);
        assert_eq!(first.record().owner, "singbox-supervisor");

        let second = try_acquire_at(&path, LeaseRecord::new(TransportId::WireGuard, "wireguard"));
        match second {
            Err(LeaseError::Busy {
                holder: Some(holder),
            }) => {
                assert_eq!(holder.backend, TransportId::SingBox);
                assert_eq!(holder.instance_id.as_deref(), Some("gw-1"));
            }
            Err(other) => panic!("expected typed busy holder, got {other}"),
            Ok(_) => panic!("second durable lease must not be granted"),
        }

        let status = probe_at(&path);
        assert_eq!(status.held_backend(), Some(TransportId::SingBox));
        drop(first);
        assert_eq!(probe_at(&path), LeaseStatus::Free);

        let next = try_acquire_at(&path, LeaseRecord::new(TransportId::WireGuard, "wireguard"))
            .expect("lease can be reacquired after release");
        assert_eq!(next.record().backend, TransportId::WireGuard);
    }

    #[test]
    fn concurrent_lease_attempts_grant_exactly_one_owner() {
        let path = temp_path("threads");
        let _cleanup = TempFiles(path.clone());
        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for index in 0..8 {
            let path = path.clone();
            let barrier = barrier.clone();
            handles.push(thread::spawn(move || {
                barrier.wait();
                let backend = if index % 2 == 0 {
                    TransportId::SingBox
                } else {
                    TransportId::WireGuard
                };
                try_acquire_at(&path, LeaseRecord::new(backend, format!("thread-{index}")))
                    .map(|guard| (guard.record().backend, guard))
                    .map_err(|error| error.to_string())
            }));
        }
        let results: Vec<_> = handles
            .into_iter()
            .map(|handle| handle.join().expect("thread"))
            .collect();
        let winners: Vec<_> = results.iter().filter(|result| result.is_ok()).collect();
        assert_eq!(winners.len(), 1, "exactly one concurrent owner may win");
        for result in &results {
            if let Err(message) = result {
                assert!(
                    message.contains("gateway backend lease is already held"),
                    "losers must see the typed busy reason, got {message}"
                );
            }
        }
    }

    #[test]
    fn transition_gate_is_exclusive_and_does_not_block_durable_lease() {
        let transition = temp_path("transition");
        let lease = temp_path("transition-lease");
        let _cleanup_transition = TempFiles(transition.clone());
        let _cleanup_lease = TempFiles(lease.clone());
        let gate = acquire_transition_at(&transition).expect("first transition");
        assert!(matches!(
            acquire_transition_at(&transition),
            Err(LeaseError::Busy { .. })
        ));
        let durable = try_acquire_at(&lease, LeaseRecord::new(TransportId::SingBox, "supervisor"))
            .expect("durable lease is independent of the transition gate");
        drop(gate);
        let gate = acquire_transition_at(&transition).expect("transition released");
        drop(gate);
        drop(durable);
    }

    #[test]
    fn probe_reports_held_unknown_and_unavailable_without_faking_free() {
        let path = temp_path("probe");
        let _cleanup = TempFiles(path.clone());
        assert_eq!(probe_at(&path), LeaseStatus::Free);
        let guard = try_acquire_at(&path, LeaseRecord::new(TransportId::SingBox, "owner")).unwrap();
        assert!(matches!(probe_at(&path), LeaseStatus::Held { .. }));
        drop(guard);
        assert_eq!(probe_at(&path), LeaseStatus::Free);

        // A directory at the lock path is not a lock file: probe must say
        // Unavailable rather than Free/Ok.
        let directory = temp_path("directory");
        fs::create_dir_all(&directory).unwrap();
        match probe_at(&directory) {
            LeaseStatus::Unavailable { reason } => {
                assert!(
                    reason.contains("not a regular file") || reason.contains("open"),
                    "{reason}"
                )
            }
            other => panic!("expected Unavailable for a directory lock path, got {other:?}"),
        }
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn lease_record_is_sanitized_and_world_accessible() {
        let path = temp_path("mode");
        let _cleanup = TempFiles(path.clone());
        let guard = try_acquire_at(
            &path,
            LeaseRecord::new(TransportId::WireGuard, "wireguard-daemon"),
        )
        .unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o666,
            "root and unprivileged backends share the lease file"
        );
        let json = serde_json::to_string(guard.record()).unwrap();
        assert!(json.contains("\"backend\":\"wireguard\""));
        assert!(json.contains("\"owner\":\"wireguard-daemon\""));
        for forbidden in ["private", "secret", "public_key", "token"] {
            assert!(
                !json.contains(forbidden),
                "record leaked {forbidden}: {json}"
            );
        }
    }
}
