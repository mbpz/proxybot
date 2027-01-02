//! Privileged-helper verification of the app's immutable device-registry
//! snapshot and shared gateway-start reconciliation (MIN-99).
//!
//! Trust chain:
//! * The snapshot file is read from one O_NOFOLLOW descriptor; it must be a
//!   regular file owned by the authorized UID with private (0600) permissions.
//! * Its HMAC-SHA256 signature uses the per-user pairing secret; its content
//!   hash covers the exact canonical device records.
//! * The helper re-reads the persistent SQLite registry read-only and rejects
//!   a snapshot whose content differs from the current registry rows.
//! * A root-owned per-UID generation file rejects replayed older snapshots.
//! * The same `RulesPresets::reconcile_singbox_start_inputs` flow used by the
//!   direct engine backend rebuilds/removes `rules/gateway-devices.json` from
//!   the immutable snapshot; no second read of the snapshot file happens.

use crate::rules_presets::{DeviceScope, GatewayStartInputs, RulesPresets, gateway_devices_path};
use proxybot_engine::device_registry::DeviceRegistry;
use proxybot_engine::gateway::device_snapshot::{
    self, DeviceRegistrySnapshot, DeviceSnapshotError, read_secure,
};
use proxybot_engine::gateway::helper_service::HelperSecret;
use std::fmt;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HELPER_STATE_DIR: &str = "/Library/Application Support/ProxyBot/helper-state";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperSnapshotError {
    Unavailable,
    Invalid(&'static str),
    Unauthenticated,
    Stale,
    Replay,
    Presets(String),
    DevicesFile(&'static str),
    Io(String),
    Database(String),
}

impl fmt::Display for HelperSnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => write!(f, "device snapshot is unavailable"),
            Self::Invalid(detail) => write!(f, "device snapshot is invalid: {detail}"),
            Self::Unauthenticated => write!(f, "device snapshot authentication failed"),
            Self::Stale => write!(f, "device snapshot is stale relative to the live registry"),
            Self::Replay => write!(f, "device snapshot generation was already accepted"),
            Self::Presets(detail) => write!(f, "persisted rule presets are invalid: {detail}"),
            Self::DevicesFile(detail) => write!(f, "generated devices file is invalid: {detail}"),
            Self::Io(detail) => write!(f, "helper snapshot I/O failed: {detail}"),
            Self::Database(detail) => write!(f, "device registry database read failed: {detail}"),
        }
    }
}

impl std::error::Error for HelperSnapshotError {}

impl From<DeviceSnapshotError> for HelperSnapshotError {
    fn from(error: DeviceSnapshotError) -> Self {
        match error {
            DeviceSnapshotError::Invalid(detail) => {
                if detail.contains("regular file") {
                    Self::Invalid("snapshot file is not a regular file")
                } else {
                    Self::Invalid("snapshot content/hash is invalid")
                }
            }
            DeviceSnapshotError::Unauthenticated => Self::Unauthenticated,
            DeviceSnapshotError::Stale => Self::Stale,
            DeviceSnapshotError::Replay => Self::Replay,
            DeviceSnapshotError::Io(_) => Self::Unavailable,
            DeviceSnapshotError::Database(detail) => Self::Database(detail),
        }
    }
}

pub fn helper_state_dir_default() -> PathBuf {
    PathBuf::from(HELPER_STATE_DIR)
}

/// Root-owned replay guard for one authorized UID.
pub struct HelperSnapshotGuard {
    uid: u32,
    state_dir: PathBuf,
    secret: HelperSecret,
}

impl HelperSnapshotGuard {
    pub fn new(uid: u32, state_dir: impl Into<PathBuf>, secret: HelperSecret) -> Self {
        Self {
            uid,
            state_dir: state_dir.into(),
            secret,
        }
    }

    fn state_file(&self) -> PathBuf {
        self.state_dir
            .join(format!("device-snapshot-{}.generation", self.uid))
    }

    fn ensure_state_dir(&self) -> Result<(), HelperSnapshotError> {
        match fs::symlink_metadata(&self.state_dir) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                    return Err(HelperSnapshotError::Invalid(
                        "helper state directory is not a real directory",
                    ));
                }
                if metadata.uid() != 0 && metadata.uid() != self.uid {
                    return Err(HelperSnapshotError::Invalid(
                        "helper state directory owner is invalid",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(&self.state_dir).map_err(|_| {
                    HelperSnapshotError::Io("cannot create helper state directory".into())
                })?;
            }
            Err(_) => return Err(HelperSnapshotError::Unavailable),
        }
        Ok(())
    }

    fn last_generation(&self) -> Result<u64, HelperSnapshotError> {
        self.ensure_state_dir()?;
        let path = self.state_file();
        match fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink()
                    || !metadata.file_type().is_file()
                    || metadata.mode() & 0o077 != 0
                    || metadata.len() > 64
                {
                    return Err(HelperSnapshotError::Invalid(
                        "snapshot generation state file is invalid",
                    ));
                }
                let text = fs::read_to_string(&path).map_err(|_| {
                    HelperSnapshotError::Io("cannot read snapshot generation state".into())
                })?;
                text.trim().parse::<u64>().map_err(|_| {
                    HelperSnapshotError::Invalid("snapshot generation state is corrupt")
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(_) => Err(HelperSnapshotError::Io(
                "cannot stat snapshot generation state".into(),
            )),
        }
    }

    fn record_generation(&self, generation: u64) -> Result<(), HelperSnapshotError> {
        self.ensure_state_dir()?;
        let path = self.state_file();
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
                return Err(HelperSnapshotError::Invalid(
                    "snapshot generation state path is not a regular file",
                ));
            }
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let temp = self.state_dir.join(format!(
            ".device-snapshot-generation.tmp-{}-{nanos}",
            std::process::id()
        ));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .map_err(|_| {
                HelperSnapshotError::Io("cannot create snapshot generation state".into())
            })?;
        let result = (|| -> std::io::Result<()> {
            file.write_all(format!("{generation}\n").as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &path)?;
            if let Ok(directory) = fs::File::open(&self.state_dir) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(HelperSnapshotError::Io(format!(
                "cannot persist snapshot generation: {error}"
            )));
        }
        Ok(())
    }

    fn validate_rules_dir(&self, data_dir: &Path) -> Result<(), HelperSnapshotError> {
        let rules = data_dir.join("rules");
        let metadata = fs::symlink_metadata(&rules)
            .map_err(|_| HelperSnapshotError::Invalid("rules directory is missing"))?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
            return Err(HelperSnapshotError::Invalid(
                "rules directory is not a real directory",
            ));
        }
        if metadata.uid() != self.uid && metadata.uid() != 0 {
            return Err(HelperSnapshotError::Invalid(
                "rules directory owner is invalid",
            ));
        }
        if metadata.mode() & 0o022 != 0 {
            return Err(HelperSnapshotError::Invalid(
                "rules directory is group/world writable",
            ));
        }
        Ok(())
    }

    fn validate_existing_devices_path(
        &self,
        devices_path: &Path,
        selected: bool,
    ) -> Result<(), HelperSnapshotError> {
        match fs::symlink_metadata(devices_path) {
            Ok(metadata)
                if metadata.file_type().is_symlink() || !metadata.file_type().is_file() =>
            {
                remove_stale_devices_file(devices_path)?;
                Err(HelperSnapshotError::DevicesFile(
                    "devices path is not a regular file",
                ))
            }
            Ok(metadata) => {
                if metadata.uid() != self.uid && metadata.uid() != 0 {
                    remove_stale_devices_file(devices_path)?;
                    return Err(HelperSnapshotError::DevicesFile(
                        "devices file owner is invalid",
                    ));
                }
                if metadata.mode() & 0o022 != 0 {
                    remove_stale_devices_file(devices_path)?;
                    return Err(HelperSnapshotError::DevicesFile(
                        "devices file is group/world writable",
                    ));
                }
                if selected {
                    Ok(())
                } else {
                    remove_stale_devices_file(devices_path)?;
                    Ok(())
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(HelperSnapshotError::Io(
                "cannot stat generated devices file".into(),
            )),
        }
    }

    /// Verify the snapshot file/authentication/live-registry binding and then
    /// reconcile the profile devices file through the shared rules flow.
    /// On any failure the stale devices file is removed (never followed) so an
    /// old selected IP cannot keep applying.
    pub fn prepare_gateway_inputs(
        &self,
        data_dir: &Path,
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        let devices_path = gateway_devices_path(data_dir);
        let result = self.prepare_inner(data_dir, &devices_path);
        if result.is_err() {
            let _ = remove_stale_devices_file(&devices_path);
        }
        result
    }

    fn prepare_inner(
        &self,
        data_dir: &Path,
        devices_path: &Path,
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        self.validate_rules_dir(data_dir)?;
        let snapshot_file = device_snapshot::snapshot_path(data_dir);
        let bytes = read_secure(&snapshot_file, Some(self.uid)).map_err(|error| match error {
            DeviceSnapshotError::Invalid(detail)
                if detail.contains("symlink") || detail.contains("regular file") =>
            {
                HelperSnapshotError::Invalid("snapshot file is a symlink or non-regular file")
            }
            DeviceSnapshotError::Io(_) => HelperSnapshotError::Unavailable,
            other => HelperSnapshotError::from(other),
        })?;
        let snapshot = DeviceRegistrySnapshot::from_bytes(&bytes)?;
        snapshot.verify(&self.secret)?;
        let last = self.last_generation()?;
        if snapshot.generation <= last {
            return Err(HelperSnapshotError::Replay);
        }
        let db_path = data_dir.join("history.sqlite");
        let live = DeviceRegistry::list_devices_read_only(&db_path)
            .map_err(|error| HelperSnapshotError::Database(format!("{error}")))?;
        snapshot.verify_matches_records(&live)?;

        let presets = RulesPresets::load(data_dir)
            .map_err(|error| HelperSnapshotError::Presets(error.to_string()))?;
        let selected = matches!(presets.device_scope, DeviceScope::Selected { .. });
        self.validate_existing_devices_path(devices_path, selected)?;
        let inputs = presets
            .reconcile_singbox_start_inputs(data_dir, &snapshot.devices)
            .map_err(|error| HelperSnapshotError::Presets(error.to_string()))?;
        self.record_generation(snapshot.generation)?;
        Ok(inputs)
    }
}

/// Remove a stale devices file/symlink without following it. Directories and
/// other non-file entries fail closed rather than being recursively removed.
pub fn remove_stale_devices_file(path: &Path) -> Result<(), HelperSnapshotError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() || metadata.file_type().is_symlink() => {
            fs::remove_file(path)
                .map_err(|_| HelperSnapshotError::Io("cannot remove stale devices file".into()))
        }
        Ok(_) => Err(HelperSnapshotError::DevicesFile(
            "devices path is not a regular file",
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(HelperSnapshotError::Io(
            "cannot inspect stale devices file".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules_presets::{DeviceScope, RulesPresets};
    use proxybot_core::{
        Confidence, DeviceResolution, DeviceStatus, DeviceTransport, IdentitySource,
    };
    use proxybot_engine::gateway::helper_service::HelperSecret;
    use proxybot_engine::{Engine, ObservedPeer, PeerObservation};
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "proxybot-helper-snapshot-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn current_uid(path: &Path) -> u32 {
        fs::metadata(path).unwrap().uid()
    }

    fn observe_phone(engine: &Engine, ip: &str) -> proxybot_core::DeviceRecord {
        let observation = PeerObservation {
            transport: DeviceTransport::SingBox,
            identity_source: IdentitySource::TunSourceIp,
            confidence: Confidence::Inferred,
            peer: ObservedPeer::TunSourceIp {
                client_ip: ip.parse().unwrap(),
                display_name: Some("Test phone".into()),
            },
            network: "lan".into(),
            generation: 1,
            instance_id: "helper-snapshot-instance".into(),
        };
        let DeviceResolution::Active(device) = engine
            .device_registry()
            .observe_observation(&observation, 1_000)
            .unwrap()
        else {
            panic!("TUN observation must register an active device");
        };
        device
    }

    fn selected_presets(device_id: &str) -> RulesPresets {
        RulesPresets {
            block_quic: true,
            device_scope: DeviceScope::Selected {
                device_ids: vec![device_id.to_string()],
            },
            ..RulesPresets::default()
        }
    }

    fn secret() -> HelperSecret {
        HelperSecret::from_slice(&[11u8; 32]).unwrap()
    }

    #[test]
    fn helper_guard_reconciles_selected_address_change_and_all_cleanup_through_shared_flow() {
        let dir = temp_dir("selected");
        let engine = Engine::open(&dir.join("history.sqlite")).unwrap();
        let device = observe_phone(&engine, "192.168.3.190");
        selected_presets(&device.device_id).save(&dir).unwrap();
        let secret = secret();
        let uid = current_uid(&dir);
        let state_dir = dir.join("helper-state");
        let guard = HelperSnapshotGuard::new(uid, &state_dir, secret.clone());
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();

        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(inputs.block_quic);
        let devices_path = gateway_devices_path(&dir);
        assert_eq!(inputs.devices.as_deref(), Some(devices_path.as_path()));
        let text = fs::read_to_string(&devices_path).unwrap();
        assert!(text.contains("192.168.3.190/32"));

        // Real registry address change + freshly captured immutable snapshot.
        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.201", device.device_id],
            )
            .unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert_eq!(inputs.devices.as_deref(), Some(devices_path.as_path()));
        let text = fs::read_to_string(&devices_path).unwrap();
        assert!(text.contains("192.168.3.201/32"));
        assert!(!text.contains("192.168.3.190"));
        let loaded = proxybot_engine::gateway::singbox_config::load_devices(&devices_path).unwrap();
        assert_eq!(loaded[0].source_ip_cidr, "192.168.3.201/32");

        RulesPresets::default().save(&dir).unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert_eq!(inputs.devices, None);
        assert!(!devices_path.exists(), "All must delete stale devices file");
    }

    #[test]
    fn helper_guard_rejects_replay_stale_tamper_symlink_and_revoked_selected() {
        let dir = temp_dir("reject");
        let engine = Engine::open(&dir.join("history.sqlite")).unwrap();
        let device = observe_phone(&engine, "192.168.3.190");
        selected_presets(&device.device_id).save(&dir).unwrap();
        let secret = secret();
        let uid = current_uid(&dir);
        let state_dir = dir.join("helper-state");
        let guard = HelperSnapshotGuard::new(uid, &state_dir, secret.clone());
        let devices_path = gateway_devices_path(&dir);
        let snapshot_file = device_snapshot::snapshot_path(&dir);

        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(devices_path.exists());

        // Replay of the already accepted generation is rejected; stale file is
        // removed so an old selected IP cannot keep applying.
        assert_eq!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Replay)
        );
        assert!(!devices_path.exists());

        // Snapshot is newer than the replay guard but stale relative to the
        // live registry after an address change.
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.202", device.device_id],
            )
            .unwrap();
        // Recreate a stale devices file to prove failure removes it.
        fs::write(&devices_path, b"{\"devices\":[]}\n").unwrap();
        fs::set_permissions(&devices_path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Stale)
        );
        assert!(!devices_path.exists());

        // Fresh snapshot for the new address is accepted.
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(
            fs::read_to_string(&devices_path)
                .unwrap()
                .contains("192.168.3.202/32")
        );

        // Tampered snapshot bytes fail authentication/hash before any backend.
        let current = fs::read_to_string(&snapshot_file).unwrap();
        fs::write(
            &snapshot_file,
            current.replace("192.168.3.202", "192.168.3.203"),
        )
        .unwrap();
        fs::set_permissions(&snapshot_file, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Unauthenticated) | Err(HelperSnapshotError::Invalid(_))
        ));
        assert!(!devices_path.exists());

        // Symlink snapshot path is rejected (and never followed).
        let real = dir.join("rules/real-snapshot.json");
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        fs::rename(&snapshot_file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &snapshot_file).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Invalid(_))
        ));
        assert!(!devices_path.exists());
        fs::remove_file(&snapshot_file).unwrap();

        // Broad permissions on the snapshot are rejected.
        fs::rename(&real, &snapshot_file).unwrap();
        fs::set_permissions(&snapshot_file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Invalid(_))
        ));
        fs::set_permissions(&snapshot_file, fs::Permissions::from_mode(0o600)).unwrap();
        // Valid snapshot again (generation still newer than accepted state).
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(devices_path.exists());

        // Real registry revocation with a fresh live snapshot fails closed and
        // removes the stale generated file.
        let revoked = engine
            .device_registry()
            .revoke_device(&device.device_id)
            .unwrap();
        assert_eq!(revoked.status, DeviceStatus::Revoked);
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Presets(_)) | Err(HelperSnapshotError::DevicesFile(_))
        ));
        assert!(!devices_path.exists());
    }

    #[test]
    fn helper_guard_rejects_symlink_and_world_writable_devices_path_without_following() {
        let dir = temp_dir("devices-path");
        let engine = Engine::open(&dir.join("history.sqlite")).unwrap();
        let device = observe_phone(&engine, "192.168.3.190");
        selected_presets(&device.device_id).save(&dir).unwrap();
        let secret = secret();
        let uid = current_uid(&dir);
        let guard = HelperSnapshotGuard::new(uid, dir.join("helper-state"), secret.clone());
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let devices_path = gateway_devices_path(&dir);
        let target = dir.join("symlink-target.json");
        fs::write(&target, b"must-not-be-followed\n").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&target, &devices_path).unwrap();

        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::DevicesFile(_))
        ));
        assert!(
            !devices_path.exists(),
            "crafted devices symlink must be removed"
        );
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "must-not-be-followed\n",
            "helper must never write through a devices-path symlink"
        );

        fs::write(
            &devices_path,
            b"{\"devices\":[{\"device_key\":\"d1\",\"source_ip_cidr\":\"192.168.9.9/32\",\"client_ip\":\"192.168.9.9\"}]}\n",
        )
        .unwrap();
        fs::set_permissions(&devices_path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::DevicesFile(_))
        ));
        assert!(!devices_path.exists());

        // The same snapshot is still accepted after the unsafe paths are gone.
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(
            fs::read_to_string(&devices_path)
                .unwrap()
                .contains("192.168.3.190/32")
        );
    }
}
