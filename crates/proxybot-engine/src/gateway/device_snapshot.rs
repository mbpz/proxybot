//! Immutable device-registry snapshots shared by the desktop backend and the
//! privileged helper (MIN-99).
//!
//! The desktop app captures the live SQLite device registry into a signed
//! snapshot immediately before asking the helper to start the transparent
//! gateway. The helper:
//!   1. verifies the snapshot file is a regular, owner-matched, private file
//!      (no symlink, no group/world access) read from one opened descriptor;
//!   2. verifies the HMAC-SHA256 signature with the per-user pairing secret;
//!   3. recomputes the content hash over the exact device records;
//!   4. re-reads the persistent registry read-only and rejects a stale snapshot
//!      whose content hash differs from the current device rows;
//!   5. reconciles the generated `--devices` file from that immutable snapshot
//!      through the same rules-preset function used by the direct backend.
//!
//! A stale generation counter is rejected by the helper's root-owned replay
//! guard (see `helper_server.rs`); this module owns the snapshot format,
//! signature, content hash and secure file I/O.

use crate::device_registry::DeviceRegistry;
use crate::gateway::helper_service::HelperSecret;
use aws_lc_rs::hmac;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use proxybot_core::DeviceRecord;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEVICE_SNAPSHOT_RELATIVE: &str = "rules/device-snapshot.json";
pub const DEVICE_SNAPSHOT_SCHEMA_VERSION: u32 = 1;
pub const MAX_SNAPSHOT_DEVICES: usize = 4096;
pub const MAX_SNAPSHOT_BYTES: u64 = 4 * 1024 * 1024;
const AUTH_PREFIX: &str = "pbs1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceSnapshotError {
    Invalid(String),
    Unauthenticated,
    Stale,
    Replay,
    Io(String),
    Database(String),
}

impl fmt::Display for DeviceSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "device snapshot invalid: {message}"),
            Self::Unauthenticated => write!(f, "device snapshot authentication failed"),
            Self::Stale => write!(f, "device snapshot is stale relative to the live registry"),
            Self::Replay => write!(
                f,
                "device snapshot generation is not newer than the last accepted snapshot"
            ),
            Self::Io(message) => write!(f, "device snapshot I/O failed: {message}"),
            Self::Database(message) => write!(f, "device registry database read failed: {message}"),
        }
    }
}

impl std::error::Error for DeviceSnapshotError {}

/// Signed immutable snapshot of the device registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceRegistrySnapshot {
    pub schema_version: u32,
    pub generation: u64,
    pub content_sha256: String,
    pub devices: Vec<DeviceRecord>,
    pub auth: String,
}

#[derive(Serialize)]
struct SignedPayload<'a> {
    schema_version: u32,
    generation: u64,
    content_sha256: &'a str,
    devices: &'a [DeviceRecord],
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn canonical_devices(records: &[DeviceRecord]) -> Result<Vec<DeviceRecord>, DeviceSnapshotError> {
    if records.len() > MAX_SNAPSHOT_DEVICES {
        return Err(DeviceSnapshotError::Invalid(
            "too many devices in registry snapshot".into(),
        ));
    }
    let mut devices = records.to_vec();
    devices.sort_by(|a, b| a.device_id.cmp(&b.device_id));
    for pair in devices.windows(2) {
        if pair[0].device_id == pair[1].device_id {
            return Err(DeviceSnapshotError::Invalid(
                "duplicate device_id in registry snapshot".into(),
            ));
        }
    }
    for device in &devices {
        if device.device_id.is_empty() || device.device_id.chars().count() > 256 {
            return Err(DeviceSnapshotError::Invalid(
                "invalid device_id in registry snapshot".into(),
            ));
        }
    }
    Ok(devices)
}

fn content_sha256(devices: &[DeviceRecord]) -> Result<String, DeviceSnapshotError> {
    let bytes = serde_json::to_vec(devices)
        .map_err(|error| DeviceSnapshotError::Invalid(error.to_string()))?;
    Ok(sha256_hex(&bytes))
}

impl DeviceRegistrySnapshot {
    /// Capture and sign the supplied live records. The vector is canonicalized
    /// by `device_id`; the content hash and HMAC bind every field.
    pub fn capture(
        records: &[DeviceRecord],
        generation: u64,
        secret: &HelperSecret,
    ) -> Result<Self, DeviceSnapshotError> {
        if generation == 0 {
            return Err(DeviceSnapshotError::Invalid(
                "generation must be positive".into(),
            ));
        }
        let devices = canonical_devices(records)?;
        let hash = content_sha256(&devices)?;
        let mut snapshot = Self {
            schema_version: DEVICE_SNAPSHOT_SCHEMA_VERSION,
            generation,
            content_sha256: hash,
            devices,
            auth: String::new(),
        };
        snapshot.sign(secret)?;
        Ok(snapshot)
    }

    fn signing_payload(&self) -> Result<Vec<u8>, DeviceSnapshotError> {
        let payload = SignedPayload {
            schema_version: self.schema_version,
            generation: self.generation,
            content_sha256: &self.content_sha256,
            devices: &self.devices,
        };
        serde_json::to_vec(&payload)
            .map_err(|error| DeviceSnapshotError::Invalid(error.to_string()))
    }

    fn sign(&mut self, secret: &HelperSecret) -> Result<(), DeviceSnapshotError> {
        let key_bytes = secret.to_raw_bytes();
        let key = hmac::Key::new(hmac::HMAC_SHA256, &key_bytes);
        let tag = hmac::sign(&key, &self.signing_payload()?);
        self.auth = format!("{AUTH_PREFIX}.{}", URL_SAFE_NO_PAD.encode(tag.as_ref()));
        Ok(())
    }

    /// Verify structure, canonical ordering, content hash and HMAC. Any
    /// tampering (including reordering or duplicate records) fails closed.
    pub fn verify(&self, secret: &HelperSecret) -> Result<(), DeviceSnapshotError> {
        if self.schema_version != DEVICE_SNAPSHOT_SCHEMA_VERSION {
            return Err(DeviceSnapshotError::Invalid(format!(
                "unsupported schema version {}",
                self.schema_version
            )));
        }
        if self.generation == 0 {
            return Err(DeviceSnapshotError::Invalid(
                "generation must be positive".into(),
            ));
        }
        if self.devices.len() > MAX_SNAPSHOT_DEVICES {
            return Err(DeviceSnapshotError::Invalid(
                "too many devices in registry snapshot".into(),
            ));
        }
        for pair in self.devices.windows(2) {
            if pair[0].device_id >= pair[1].device_id {
                return Err(DeviceSnapshotError::Invalid(
                    "devices are not canonically ordered or contain duplicates".into(),
                ));
            }
        }
        let expected_hash = content_sha256(&self.devices)?;
        if self.content_sha256 != expected_hash {
            return Err(DeviceSnapshotError::Invalid(
                "content hash does not match device records".into(),
            ));
        }
        let Some(tag_text) = self.auth.strip_prefix(&format!("{AUTH_PREFIX}.")) else {
            return Err(DeviceSnapshotError::Unauthenticated);
        };
        let tag = URL_SAFE_NO_PAD
            .decode(tag_text)
            .map_err(|_| DeviceSnapshotError::Unauthenticated)?;
        let key_bytes = secret.to_raw_bytes();
        let key = hmac::Key::new(hmac::HMAC_SHA256, &key_bytes);
        hmac::verify(&key, &self.signing_payload()?, &tag)
            .map_err(|_| DeviceSnapshotError::Unauthenticated)
    }

    /// Verify that the snapshot content matches the persistent live registry
    /// captured through a read-only connection.
    pub fn verify_matches_records(
        &self,
        live_records: &[DeviceRecord],
    ) -> Result<(), DeviceSnapshotError> {
        let live = canonical_devices(live_records)?;
        let live_hash = content_sha256(&live)?;
        if live_hash != self.content_sha256 || live != self.devices {
            return Err(DeviceSnapshotError::Stale);
        }
        Ok(())
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, DeviceSnapshotError> {
        let mut bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| DeviceSnapshotError::Invalid(error.to_string()))?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
            return Err(DeviceSnapshotError::Invalid(
                "serialized snapshot is too large".into(),
            ));
        }
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DeviceSnapshotError> {
        if bytes.is_empty() || bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
            return Err(DeviceSnapshotError::Invalid(
                "snapshot bytes are empty or too large".into(),
            ));
        }
        serde_json::from_slice(bytes)
            .map_err(|error| DeviceSnapshotError::Invalid(format!("invalid JSON: {error}")))
    }
}

pub fn snapshot_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DEVICE_SNAPSHOT_RELATIVE)
}

/// Read the persistent registry read-only and capture a signed snapshot.
pub fn capture_live_snapshot(
    db_path: &Path,
    generation: u64,
    secret: &HelperSecret,
) -> Result<DeviceRegistrySnapshot, DeviceSnapshotError> {
    let records = DeviceRegistry::list_devices_read_only(db_path)
        .map_err(|error| DeviceSnapshotError::Database(format!("{error}")))?;
    DeviceRegistrySnapshot::capture(&records, generation, secret)
}

/// Write a fresh signed snapshot for the profile. Generation is monotonic:
/// `max(now_ms, previous_generation + 1)`. The path must not be a symlink or
/// non-regular file; writes use an exclusive temp file + fsync + rename.
pub fn write_live_snapshot(
    data_dir: &Path,
    secret: &HelperSecret,
) -> Result<(DeviceRegistrySnapshot, PathBuf), DeviceSnapshotError> {
    let db_path = data_dir.join("history.sqlite");
    let records = DeviceRegistry::list_devices_read_only(&db_path)
        .map_err(|error| DeviceSnapshotError::Database(format!("{error}")))?;
    let path = snapshot_path(data_dir);
    let previous_generation = match fs::symlink_metadata(&path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
                return Err(DeviceSnapshotError::Invalid(
                    "existing device snapshot path is not a regular file".into(),
                ));
            }
            read_secure(&path, None)
                .ok()
                .and_then(|bytes| DeviceRegistrySnapshot::from_bytes(&bytes).ok())
                .map(|snapshot| snapshot.generation)
                .unwrap_or(0)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(DeviceSnapshotError::Io(error.to_string())),
    };
    let generation = now_ms().max(previous_generation.saturating_add(1)).max(1);
    let snapshot = DeviceRegistrySnapshot::capture(&records, generation, secret)?;
    let bytes = snapshot.to_bytes()?;
    write_private_atomic(&path, &bytes)?;
    Ok((snapshot, path))
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), DeviceSnapshotError> {
    let parent = path
        .parent()
        .ok_or_else(|| DeviceSnapshotError::Io("snapshot path has no parent".into()))?;
    fs::create_dir_all(parent).map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(DeviceSnapshotError::Invalid(
                "device snapshot path is not a regular file".into(),
            ));
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp = parent.join(format!(
        ".device-snapshot.tmp-{}-{nanos}",
        std::process::id()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        if let Ok(directory) = fs::File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(DeviceSnapshotError::Io(error.to_string()));
    }
    Ok(())
}

/// Securely read a snapshot file in one opened descriptor: reject symlinks,
/// directories, non-private modes, wrong owners and oversized files. On unix
/// the file is reopened with O_NOFOLLOW so a symlink swap cannot be followed.
pub fn read_secure(path: &Path, expected_uid: Option<u32>) -> Result<Vec<u8>, DeviceSnapshotError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(DeviceSnapshotError::Invalid(
            "snapshot path is not a regular file".into(),
        ));
    }
    if metadata.len() == 0 || metadata.len() > MAX_SNAPSHOT_BYTES {
        return Err(DeviceSnapshotError::Invalid(
            "snapshot file size is invalid".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        if metadata.mode() & 0o077 != 0 {
            return Err(DeviceSnapshotError::Invalid(
                "snapshot file permissions are too broad".into(),
            ));
        }
        if let Some(uid) = expected_uid {
            if metadata.uid() != uid {
                return Err(DeviceSnapshotError::Invalid(
                    "snapshot file owner differs from the authorized user".into(),
                ));
            }
        }
        let mut options = OpenOptions::new();
        options
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        let file = options
            .open(path)
            .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
        let opened = file
            .metadata()
            .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
        if !opened.file_type().is_file()
            || opened.len() != metadata.len()
            || opened.mode() & 0o077 != 0
            || expected_uid.is_some_and(|uid| opened.uid() != uid)
        {
            return Err(DeviceSnapshotError::Invalid(
                "snapshot file changed while being opened".into(),
            ));
        }
        let mut bytes = Vec::new();
        file.take(MAX_SNAPSHOT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
        if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
            return Err(DeviceSnapshotError::Invalid(
                "snapshot file grew while being read".into(),
            ));
        }
        Ok(bytes)
    }
    #[cfg(not(unix))]
    {
        let mut bytes = Vec::new();
        OpenOptions::new()
            .read(true)
            .open(path)
            .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?
            .take(MAX_SNAPSHOT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| DeviceSnapshotError::Io(error.to_string()))?;
        if bytes.len() as u64 > MAX_SNAPSHOT_BYTES {
            return Err(DeviceSnapshotError::Invalid(
                "snapshot file is too large".into(),
            ));
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxybot_core::{DeviceStatus, DeviceTransport};

    fn record(id: &str, ip: &str) -> DeviceRecord {
        DeviceRecord {
            device_id: id.into(),
            transport: DeviceTransport::SingBox,
            identity_source: "tun_source_ip".into(),
            confidence: "inferred".into(),
            public_key: None,
            tunnel_addr: None,
            source_ip: Some(ip.parse().unwrap()),
            display_name: "Test phone".into(),
            notes: String::new(),
            status: DeviceStatus::Active,
            network: Some("lan".into()),
            generation: Some(1),
            instance_id: Some("instance".into()),
            first_seen_at_ms: 1,
            last_seen_at_ms: 2,
            last_session_at_ms: None,
            session_count: 1,
            revoked_at_ms: None,
            created_at_ms: 1,
            updated_at_ms: 2,
        }
    }

    fn secret() -> HelperSecret {
        HelperSecret::from_slice(&[7u8; 32]).unwrap()
    }

    #[test]
    fn snapshot_signs_verifies_and_binds_content_hash_and_generation() {
        let secret = secret();
        let records = vec![
            record("dev-b", "192.168.3.11"),
            record("dev-a", "192.168.3.10"),
        ];
        let snapshot = DeviceRegistrySnapshot::capture(&records, 7, &secret).unwrap();
        assert_eq!(snapshot.devices[0].device_id, "dev-a");
        snapshot.verify(&secret).unwrap();
        snapshot.verify_matches_records(&records).unwrap();
        let mut reordered = snapshot.clone();
        reordered.devices.reverse();
        assert!(matches!(
            reordered.verify(&secret),
            Err(DeviceSnapshotError::Invalid(_))
        ));
        let mut changed = snapshot.clone();
        changed.generation += 1;
        assert_eq!(
            changed.verify(&secret),
            Err(DeviceSnapshotError::Unauthenticated)
        );
        let mut stale_records = records.clone();
        stale_records[0].source_ip = Some("192.168.3.99".parse().unwrap());
        assert_eq!(
            snapshot.verify_matches_records(&stale_records),
            Err(DeviceSnapshotError::Stale)
        );
    }

    #[test]
    fn snapshot_secure_read_rejects_symlink_broad_mode_and_wrong_owner() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-snapshot-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target.json");
        fs::write(&target, b"{}").unwrap();
        let link = dir.join("link.json");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(matches!(
            read_secure(&link, None),
            Err(DeviceSnapshotError::Invalid(_))
        ));
        let private = dir.join("private.json");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            use std::os::unix::fs::PermissionsExt as _;
            fs::write(&private, b"{}").unwrap();
            fs::set_permissions(&private, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(matches!(
                read_secure(&private, None),
                Err(DeviceSnapshotError::Invalid(_))
            ));
            fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
            let uid = fs::metadata(&private).unwrap().uid();
            assert!(read_secure(&private, Some(uid)).is_ok());
            assert!(matches!(
                read_secure(&private, Some(uid.wrapping_add(1))),
                Err(DeviceSnapshotError::Invalid(_))
            ));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
