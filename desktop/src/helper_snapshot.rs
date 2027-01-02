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

use crate::rules_presets::{GatewayStartInputs, RuleTransport, RulesPresets};
use proxybot_engine::device_registry::DeviceRegistry;
use proxybot_engine::gateway::device_snapshot::{
    self, DeviceRegistrySnapshot, DeviceSnapshotError, read_secure,
};
use proxybot_engine::gateway::helper_service::HelperSecret;
use std::fmt;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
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
        let is_default = self.state_dir == helper_state_dir_default();
        match fs::symlink_metadata(&self.state_dir) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                    return Err(HelperSnapshotError::Invalid(
                        "helper state directory is not a real directory",
                    ));
                }
                if is_default {
                    if metadata.uid() != 0 || metadata.mode() & 0o077 != 0 {
                        return Err(HelperSnapshotError::Invalid(
                            "production helper state directory must be root-owned 0700",
                        ));
                    }
                } else if metadata.uid() != 0 && metadata.uid() != self.uid {
                    return Err(HelperSnapshotError::Invalid(
                        "helper state directory owner is invalid",
                    ));
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir_all(&self.state_dir).map_err(|_| {
                    HelperSnapshotError::Io("cannot create helper state directory".into())
                })?;
                fs::set_permissions(&self.state_dir, fs::Permissions::from_mode(0o700)).map_err(
                    |_| HelperSnapshotError::Io("cannot secure helper state directory".into()),
                )?;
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

    /// Verify the snapshot file/authentication/live-registry binding and
    /// render the devices payload purely in memory. The only file the helper
    /// writes is its own root-controlled state devices file; it never creates,
    /// renames or removes anything under the user's home/profile, and never
    /// follows user-controlled ancestors for a write.
    pub fn prepare_gateway_inputs(
        &self,
        data_dir: &Path,
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        self.prepare_inner(data_dir, None)
    }

    #[cfg(test)]
    fn prepare_gateway_inputs_with_hook(
        &self,
        data_dir: &Path,
        after_validate: &dyn Fn(),
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        self.prepare_inner(data_dir, Some(after_validate))
    }

    pub fn state_devices_path(&self) -> PathBuf {
        state_devices_path(&self.state_dir, self.uid)
    }

    fn prepare_inner(
        &self,
        data_dir: &Path,
        after_validate: Option<&dyn Fn()>,
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        let result = self.prepare_validated(data_dir, after_validate);
        if result.is_err() {
            let _ = remove_stale_devices_file(&self.state_devices_path());
        }
        result
    }

    fn prepare_validated(
        &self,
        data_dir: &Path,
        after_validate: Option<&dyn Fn()>,
    ) -> Result<GatewayStartInputs, HelperSnapshotError> {
        self.ensure_state_dir()?;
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
        let applied = presets
            .apply(RuleTransport::GatewaySingBox)
            .map_err(|error| HelperSnapshotError::Presets(error.to_string()))?;
        let rendered = presets
            .render_gateway_devices_for_records(RuleTransport::GatewaySingBox, &snapshot.devices)
            .map_err(|error| HelperSnapshotError::Presets(error.to_string()))?;
        // All validation/normalization is complete in memory. A test hook can
        // now swap user-controlled ancestors; from here on the helper touches
        // only its root-controlled state directory.
        if let Some(hook) = after_validate {
            hook();
        }
        let state_devices = self.state_devices_path();
        let inputs = match rendered {
            Some(json) => {
                write_private_atomic_state(&self.state_dir, &state_devices, json.as_bytes())?;
                proxybot_engine::gateway::singbox_config::load_devices(&state_devices).map_err(
                    |_| {
                        HelperSnapshotError::DevicesFile(
                            "root-owned devices copy failed engine validation",
                        )
                    },
                )?;
                GatewayStartInputs {
                    block_quic: applied.block_quic,
                    devices: Some(state_devices.clone()),
                }
            }
            None => {
                remove_stale_devices_file(&state_devices)?;
                GatewayStartInputs {
                    block_quic: applied.block_quic,
                    devices: None,
                }
            }
        };
        self.record_generation(snapshot.generation)?;
        Ok(inputs)
    }
}

pub fn state_devices_path(state_dir: &Path, uid: u32) -> PathBuf {
    state_dir.join(format!("gateway-devices-{uid}.json"))
}

/// Remove the helper's root-owned authorization/generation/staged-devices
/// state for an uninstall. Only fixed helper-state files are removed; no user
/// profile data is touched. Called from the authenticated helper
/// `uninstall_service` operation before SMAppService unregisters the daemon,
/// so a later reinstall can bind to a different console UID.
pub fn clear_helper_state_for_uid(state_dir: &Path, uid: u32) -> Result<(), HelperSnapshotError> {
    match fs::symlink_metadata(state_dir) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                return Err(HelperSnapshotError::Invalid(
                    "helper state directory is not a real directory",
                ));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            return Err(HelperSnapshotError::Io(
                "cannot inspect helper state directory".into(),
            ));
        }
    }
    let names = [
        "authorized-uid".to_string(),
        format!("device-snapshot-{uid}.generation"),
        format!("gateway-devices-{uid}.json"),
    ];
    for name in names {
        let path = state_dir.join(name);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() || metadata.file_type().is_symlink() => {
                fs::remove_file(&path).map_err(|_| {
                    HelperSnapshotError::Io("cannot clear helper state file".into())
                })?;
            }
            Ok(_) => {
                return Err(HelperSnapshotError::DevicesFile(
                    "helper state path is not a regular file",
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err(HelperSnapshotError::Io(
                    "cannot inspect helper state file".into(),
                ));
            }
        }
    }
    Ok(())
}

fn write_private_atomic_state(
    state_dir: &Path,
    path: &Path,
    bytes: &[u8],
) -> Result<(), HelperSnapshotError> {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(HelperSnapshotError::DevicesFile(
                "root-owned devices path is not a regular file",
            ));
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let temp = state_dir.join(format!(
        ".gateway-devices.tmp-{}-{nanos}",
        std::process::id()
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .map_err(|_| HelperSnapshotError::Io("cannot create state devices file".into()))?;
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        if let Ok(directory) = fs::File::open(state_dir) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp);
        return Err(HelperSnapshotError::Io(format!(
            "cannot persist state devices file: {error}"
        )));
    }
    Ok(())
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
    use crate::rules_presets::{DeviceScope, RulesPresets, gateway_devices_path};
    use proxybot_core::{
        Confidence, DeviceResolution, DeviceStatus, DeviceTransport, IdentitySource,
    };
    use proxybot_engine::gateway::helper_service::HelperSecret;
    use proxybot_engine::{Engine, ObservedPeer, PeerObservation};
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

    fn setup(
        tag: &str,
    ) -> (
        PathBuf,
        Engine,
        proxybot_core::DeviceRecord,
        HelperSecret,
        u32,
        PathBuf,
    ) {
        let profile = temp_dir(&format!("profile-{tag}"));
        let state_root = temp_dir(&format!("state-root-{tag}"));
        let state_dir = state_root.join("state");
        let engine = Engine::open(&profile.join("history.sqlite")).unwrap();
        let device = observe_phone(&engine, "192.168.3.190");
        selected_presets(&device.device_id).save(&profile).unwrap();
        let secret = secret();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&profile, &secret).unwrap();
        let uid = current_uid(&profile);
        (profile, engine, device, secret, uid, state_dir)
    }

    fn sentinel(profile: &Path) -> PathBuf {
        let devices_path = gateway_devices_path(profile);
        fs::write(&devices_path, b"user-owned-sentinel\n").unwrap();
        fs::set_permissions(&devices_path, fs::Permissions::from_mode(0o644)).unwrap();
        devices_path
    }

    #[test]
    fn helper_guard_reconciles_selected_address_change_and_all_cleanup_without_touching_profile() {
        let (dir, _engine, device, secret, uid, state_dir) = setup("selected");
        let guard = HelperSnapshotGuard::new(uid, &state_dir, secret.clone());
        let profile_devices = sentinel(&dir);
        let state_devices = guard.state_devices_path();
        assert!(
            !state_devices.starts_with(&dir),
            "helper state must be outside the user profile"
        );

        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(inputs.block_quic);
        assert_eq!(inputs.devices.as_deref(), Some(state_devices.as_path()));
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );
        let text = fs::read_to_string(&state_devices).unwrap();
        assert!(text.contains("192.168.3.190/32"));
        #[cfg(unix)]
        {
            assert_eq!(
                fs::symlink_metadata(&state_devices).unwrap().mode() & 0o077,
                0
            );
            assert_eq!(fs::symlink_metadata(&state_dir).unwrap().mode() & 0o077, 0);
        }

        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.201", device.device_id],
            )
            .unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert_eq!(inputs.devices.as_deref(), Some(state_devices.as_path()));
        let text = fs::read_to_string(&state_devices).unwrap();
        assert!(text.contains("192.168.3.201/32"));
        assert!(!text.contains("192.168.3.190"));
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );
        let loaded =
            proxybot_engine::gateway::singbox_config::load_devices(&state_devices).unwrap();
        assert_eq!(loaded[0].source_ip_cidr, "192.168.3.201/32");

        RulesPresets::default().save(&dir).unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let inputs = guard.prepare_gateway_inputs(&dir).unwrap();
        assert_eq!(inputs.devices, None);
        assert!(
            !state_devices.exists(),
            "All must remove the helper-owned devices copy"
        );
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );
    }

    #[test]
    fn helper_guard_rejects_replay_stale_tamper_symlink_and_revoked_selected() {
        let (dir, engine, device, secret, uid, state_dir) = setup("reject");
        let guard = HelperSnapshotGuard::new(uid, &state_dir, secret.clone());
        let profile_devices = sentinel(&dir);
        let state_devices = guard.state_devices_path();
        let snapshot_file = device_snapshot::snapshot_path(&dir);

        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(state_devices.exists());
        assert_eq!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Replay)
        );
        assert!(!state_devices.exists());
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );

        // Snapshot newer than the replay guard but stale relative to live DB.
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let connection = rusqlite::Connection::open(dir.join("history.sqlite")).unwrap();
        connection
            .execute(
                "UPDATE devices SET source_ip = ?1, updated_at_ms = updated_at_ms + 1 WHERE device_id = ?2",
                rusqlite::params!["192.168.3.202", device.device_id],
            )
            .unwrap();
        assert_eq!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Stale)
        );
        assert!(!state_devices.exists());
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );

        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(
            fs::read_to_string(&state_devices)
                .unwrap()
                .contains("192.168.3.202/32")
        );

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
        assert!(!state_devices.exists());

        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        let real = dir.join("rules/real-snapshot.json");
        fs::rename(&snapshot_file, &real).unwrap();
        std::os::unix::fs::symlink(&real, &snapshot_file).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Invalid(_))
        ));
        assert!(!state_devices.exists());
        fs::remove_file(&snapshot_file).unwrap();
        fs::rename(&real, &snapshot_file).unwrap();
        fs::set_permissions(&snapshot_file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            guard.prepare_gateway_inputs(&dir),
            Err(HelperSnapshotError::Invalid(_))
        ));
        fs::set_permissions(&snapshot_file, fs::Permissions::from_mode(0o600)).unwrap();
        proxybot_engine::gateway::device_snapshot::write_live_snapshot(&dir, &secret).unwrap();
        guard.prepare_gateway_inputs(&dir).unwrap();
        assert!(state_devices.exists());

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
        assert!(!state_devices.exists());
        assert_eq!(
            fs::read_to_string(&profile_devices).unwrap(),
            "user-owned-sentinel\n"
        );
    }

    #[test]
    fn helper_guard_writes_only_root_state_after_user_ancestor_symlink_swap() {
        let (dir, _engine, _device, secret, uid, state_dir) = setup("ancestor-swap");
        let guard = HelperSnapshotGuard::new(uid, &state_dir, secret.clone());
        let target = temp_dir("ancestor-target");
        let rules = dir.join("rules");
        let hook = || {
            fs::remove_dir_all(&rules).unwrap();
            std::os::unix::fs::symlink(&target, &rules).unwrap();
        };
        let inputs = guard.prepare_gateway_inputs_with_hook(&dir, &hook).unwrap();
        let state_devices = guard.state_devices_path();
        assert_eq!(inputs.devices.as_deref(), Some(state_devices.as_path()));
        let text = fs::read_to_string(&state_devices).unwrap();
        assert!(text.contains("192.168.3.190/32"));
        assert_eq!(
            fs::read_dir(&target).unwrap().count(),
            0,
            "root helper must not follow a user-controlled ancestor symlink for writes"
        );
        assert!(
            fs::symlink_metadata(&rules)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(state_devices.starts_with(&state_dir));
    }
}
