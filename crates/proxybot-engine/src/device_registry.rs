//! Persistent, SQLite-backed device identity registry.
//!
//! Identity is transport-owned evidence, not application login identity:
//! * WireGuard peers are keyed only by their transport-confirmed public key;
//!   tunnel addresses are mutable metadata and never identity keys.
//! * TUN peers are inferred source IPs. Their observation is scoped to the
//!   authenticated gateway network generation so a reused IP in a later
//!   generation becomes a separate device instead of silently merging.
//! * Unknown handoffs never receive a device_id.
//! * Revoked keys stay reserved (cannot silently reactivate); explicit delete
//!   removes the registry row and unlinks historical request rows.

use crate::api::Lifecycle;
use anyhow::{Context, Result as AnyResult};
use proxybot_core::error::CoreError;
use proxybot_core::identity::{
    normalize_display_name, tun_identity_key, validate_notes, wireguard_identity_key, Confidence,
    DeviceRecord, DeviceResolution, DeviceStatus, DeviceTransport, IdentitySource,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use std::fmt::Write as _;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// The peer evidence carried by a verified observation. Unknown observations
/// never create or update a registry row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObservedPeer {
    Unknown,
    TunSourceIp {
        client_ip: IpAddr,
        display_name: Option<String>,
    },
    WireGuardPeer {
        transport_peer_id: String,
        tunnel_addr: IpAddr,
        display_name: Option<String>,
    },
}

/// Transport-neutral input to device admission. Adapters convert their own
/// verified handoff/signing types into this shared engine contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerObservation {
    pub transport: DeviceTransport,
    pub identity_source: IdentitySource,
    pub confidence: Confidence,
    pub peer: ObservedPeer,
    pub network: String,
    pub generation: u64,
    pub instance_id: String,
}

impl PeerObservation {
    pub fn display_name(&self) -> Option<&str> {
        match &self.peer {
            ObservedPeer::Unknown => None,
            ObservedPeer::TunSourceIp { display_name, .. }
            | ObservedPeer::WireGuardPeer { display_name, .. } => display_name.as_deref(),
        }
    }
}

/// Implemented by the Lite adapter's verified handoff type (and available for
/// engine/future frontend callers) so the registry never guesses identity.
pub trait VerifiedPeer {
    fn observation(&self) -> PeerObservation;
}

impl VerifiedPeer for PeerObservation {
    fn observation(&self) -> PeerObservation {
        self.clone()
    }
}

#[derive(Clone)]
pub struct DeviceRegistry {
    conn: Arc<Mutex<Connection>>,
    lifecycle: Option<Arc<Lifecycle>>,
}

const DEVICE_COLUMNS: &str = "device_id, transport, identity_source, confidence, public_key, tunnel_addr, source_ip, \
     display_name, notes, status, network, generation, instance_id, first_seen_at_ms, \
     last_seen_at_ms, last_session_at_ms, session_count, revoked_at_ms, created_at_ms, updated_at_ms";

/// Additive migration called by `Store::open` for both new and legacy DBs.
pub(crate) fn migrate(conn: &Connection) -> AnyResult<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS devices (
            device_id TEXT PRIMARY KEY,
            identity_key TEXT NOT NULL UNIQUE,
            transport TEXT NOT NULL CHECK (transport IN ('singbox', 'wireguard')),
            identity_source TEXT NOT NULL,
            confidence TEXT NOT NULL,
            public_key TEXT,
            tunnel_addr TEXT,
            source_ip TEXT,
            display_name TEXT NOT NULL,
            notes TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'revoked')),
            network TEXT,
            generation INTEGER,
            instance_id TEXT,
            first_seen_at_ms INTEGER NOT NULL,
            last_seen_at_ms INTEGER NOT NULL,
            last_session_at_ms INTEGER,
            session_count INTEGER NOT NULL DEFAULT 0,
            revoked_at_ms INTEGER,
            created_at_ms INTEGER NOT NULL,
            updated_at_ms INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_devices_transport_status ON devices(transport, status);
        CREATE INDEX IF NOT EXISTS idx_devices_public_key ON devices(public_key);
        CREATE INDEX IF NOT EXISTS idx_devices_source_ip ON devices(source_ip);
        "#,
    )
    .context("migrate device registry tables")
}

fn parse_ip_column(value: Option<String>, column: usize) -> rusqlite::Result<Option<IpAddr>> {
    match value {
        None => Ok(None),
        Some(value) => value.parse::<IpAddr>().map(Some).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                column,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        }),
    }
}

fn conversion_error(column: usize, value: String) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        column,
        rusqlite::types::Type::Text,
        Box::new(std::io::Error::new(std::io::ErrorKind::InvalidData, value)),
    )
}

fn map_device(row: &rusqlite::Row<'_>) -> rusqlite::Result<DeviceRecord> {
    let transport_raw: String = row.get(1)?;
    let transport = DeviceTransport::parse(&transport_raw).ok_or_else(|| {
        conversion_error(1, format!("invalid device transport {transport_raw:?}"))
    })?;
    let status_raw: String = row.get(9)?;
    let status = DeviceStatus::parse(&status_raw)
        .ok_or_else(|| conversion_error(9, format!("invalid device status {status_raw:?}")))?;
    let generation_raw: Option<i64> = row.get(11)?;
    let session_count_raw: i64 = row.get(16)?;
    Ok(DeviceRecord {
        device_id: row.get(0)?,
        transport,
        identity_source: row.get(2)?,
        confidence: row.get(3)?,
        public_key: row.get(4)?,
        tunnel_addr: parse_ip_column(row.get(5)?, 5)?,
        source_ip: parse_ip_column(row.get(6)?, 6)?,
        display_name: row.get(7)?,
        notes: row.get(8)?,
        status,
        network: row.get(10)?,
        generation: generation_raw.map(|value| value.max(0) as u64),
        instance_id: row.get(12)?,
        first_seen_at_ms: row.get(13)?,
        last_seen_at_ms: row.get(14)?,
        last_session_at_ms: row.get(15)?,
        session_count: session_count_raw.max(0) as u64,
        revoked_at_ms: row.get(17)?,
        created_at_ms: row.get(18)?,
        updated_at_ms: row.get(19)?,
    })
}

fn internal(message: impl Into<String>) -> CoreError {
    CoreError::Internal {
        message: message.into(),
    }
}

fn db_error(error: rusqlite::Error) -> CoreError {
    internal(error.to_string())
}

fn lock_registry(
    conn: &Arc<Mutex<Connection>>,
) -> Result<std::sync::MutexGuard<'_, Connection>, CoreError> {
    conn.lock()
        .map_err(|_| internal("device registry lock poisoned"))
}

fn generate_device_id() -> Result<String, CoreError> {
    let mut bytes = [0u8; 16];
    aws_lc_rs::rand::fill(&mut bytes[..]).map_err(|_| internal("OS random generation failed"))?;
    let mut id = String::from("dev_");
    for byte in bytes {
        let _ = write!(&mut id, "{byte:02x}");
    }
    Ok(id)
}

fn unique_display_name(
    tx: &Transaction<'_>,
    preferred: &str,
    exclude_device_id: Option<&str>,
) -> Result<String, CoreError> {
    let base = normalize_display_name(preferred)?;
    let mut suffix = 2u32;
    let mut candidate = base.clone();
    loop {
        let exists: i64 = match exclude_device_id {
            Some(device_id) => tx
                .query_row(
                    "SELECT COUNT(*) FROM devices WHERE display_name = ?1 AND device_id <> ?2",
                    params![candidate, device_id],
                    |row| row.get(0),
                )
                .map_err(db_error)?,
            None => tx
                .query_row(
                    "SELECT COUNT(*) FROM devices WHERE display_name = ?1",
                    params![candidate],
                    |row| row.get(0),
                )
                .map_err(db_error)?,
        };
        if exists == 0 {
            return Ok(candidate);
        }
        if suffix == u32::MAX {
            return Err(internal("could not allocate a unique display name"));
        }
        let suffix_text = format!(" ({suffix})");
        let max_base =
            proxybot_core::MAX_DISPLAY_NAME_CHARS.saturating_sub(suffix_text.chars().count());
        let truncated: String = base.chars().take(max_base).collect();
        candidate = format!("{truncated}{suffix_text}");
        suffix += 1;
    }
}

fn default_display_name(transport: DeviceTransport, device_id: &str) -> String {
    let short: String = device_id.chars().skip(4).take(8).collect();
    match transport {
        DeviceTransport::WireGuard => format!("WireGuard device {short}"),
        DeviceTransport::SingBox => format!("TUN device {short}"),
    }
}

fn fetch_device_by_id(
    conn: &Connection,
    device_id: &str,
) -> Result<Option<DeviceRecord>, CoreError> {
    conn.query_row(
        &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE device_id = ?1"),
        params![device_id],
        map_device,
    )
    .optional()
    .map_err(db_error)
}

fn fetch_device_by_identity(
    conn: &Connection,
    identity_key: &str,
) -> Result<Option<DeviceRecord>, CoreError> {
    conn.query_row(
        &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE identity_key = ?1"),
        params![identity_key],
        map_device,
    )
    .optional()
    .map_err(db_error)
}

struct Observation<'a> {
    transport: DeviceTransport,
    identity_key: String,
    identity_source: &'static str,
    confidence: &'static str,
    public_key: Option<&'a str>,
    tunnel_addr: Option<IpAddr>,
    source_ip: Option<IpAddr>,
    network: &'a str,
    generation: u64,
    instance_id: &'a str,
    display_name: Option<&'a str>,
}

impl DeviceRegistry {
    pub(crate) fn new(conn: Arc<Mutex<Connection>>) -> Self {
        Self {
            conn,
            lifecycle: None,
        }
    }

    /// Bind this handle to the owning engine lifecycle so reads and writes
    /// reject once the engine is cancelled, closed, or failed.
    pub(crate) fn with_lifecycle(mut self, lifecycle: Arc<Lifecycle>) -> Self {
        self.lifecycle = Some(lifecycle);
        self
    }

    fn ensure_active(&self) -> Result<(), CoreError> {
        if let Some(lifecycle) = &self.lifecycle {
            if let Some(error) = lifecycle.rejected_error() {
                return Err(error);
            }
        }
        Ok(())
    }

    /// Resolve a verified gateway handoff to a stable device row. This is the
    /// only admission point for registry entries; it never guesses an
    /// association from time, host, domain, port or socket reuse.
    pub fn observe_verified(
        &self,
        verified: &impl VerifiedPeer,
        now_ms: i64,
    ) -> Result<DeviceResolution, CoreError> {
        self.ensure_active()?;
        let observation = verified.observation();
        self.observe_observation(&observation, now_ms)
    }

    /// Resolve an adapter-neutral observation. Unknown peers never create a row.
    pub fn observe_observation(
        &self,
        observation: &PeerObservation,
        now_ms: i64,
    ) -> Result<DeviceResolution, CoreError> {
        self.ensure_active()?;
        let now_ms = now_ms.max(1);
        let display_name = observation.display_name();
        let prepared = match &observation.peer {
            ObservedPeer::Unknown => return Ok(DeviceResolution::Unknown),
            ObservedPeer::WireGuardPeer {
                transport_peer_id,
                tunnel_addr,
                ..
            } => Observation {
                transport: observation.transport,
                identity_key: wireguard_identity_key(transport_peer_id),
                identity_source: observation.identity_source.as_str(),
                confidence: observation.confidence.as_str(),
                public_key: Some(transport_peer_id.as_str()),
                tunnel_addr: Some(*tunnel_addr),
                source_ip: None,
                network: &observation.network,
                generation: observation.generation,
                instance_id: &observation.instance_id,
                display_name,
            },
            ObservedPeer::TunSourceIp { client_ip, .. } => Observation {
                transport: observation.transport,
                identity_key: tun_identity_key(
                    &observation.network,
                    &observation.instance_id,
                    observation.generation,
                    *client_ip,
                ),
                identity_source: observation.identity_source.as_str(),
                confidence: observation.confidence.as_str(),
                public_key: None,
                tunnel_addr: None,
                source_ip: Some(*client_ip),
                network: &observation.network,
                generation: observation.generation,
                instance_id: &observation.instance_id,
                display_name,
            },
        };
        self.observe(&prepared, now_ms)
    }

    fn observe(
        &self,
        observation: &Observation<'_>,
        now_ms: i64,
    ) -> Result<DeviceResolution, CoreError> {
        self.ensure_active()?;
        let mut conn = lock_registry(&self.conn)?;
        let tx = conn.transaction().map_err(db_error)?;
        let existing = fetch_device_by_identity(&tx, &observation.identity_key)?;
        if let Some(existing) = existing {
            if existing.status == DeviceStatus::Revoked {
                return Ok(DeviceResolution::Revoked(existing));
            }
            let generation = i64::try_from(observation.generation).unwrap_or(i64::MAX);
            tx.execute(
                "UPDATE devices SET transport = ?1, identity_source = ?2, confidence = ?3,
                    public_key = ?4, tunnel_addr = ?5, source_ip = ?6, network = ?7,
                    generation = ?8, instance_id = ?9, last_seen_at_ms = ?10,
                    last_session_at_ms = ?10, session_count = session_count + 1,
                    updated_at_ms = ?10 WHERE device_id = ?11",
                params![
                    observation.transport.as_str(),
                    observation.identity_source,
                    observation.confidence,
                    observation.public_key,
                    observation.tunnel_addr.map(|ip| ip.to_string()),
                    observation.source_ip.map(|ip| ip.to_string()),
                    observation.network,
                    generation,
                    observation.instance_id,
                    now_ms,
                    existing.device_id,
                ],
            )
            .map_err(db_error)?;
            let updated = fetch_device_by_id(&tx, &existing.device_id)?
                .ok_or_else(|| internal("device disappeared while updating"))?;
            tx.commit().map_err(db_error)?;
            return Ok(DeviceResolution::Active(updated));
        }

        let preferred = observation
            .display_name
            .map(str::to_string)
            .unwrap_or_else(|| default_display_name(observation.transport, "dev_00000000"));
        let mut device_id = generate_device_id()?;
        for _ in 0..8 {
            if fetch_device_by_id(&tx, &device_id)?.is_none() {
                break;
            }
            device_id = generate_device_id()?;
        }
        if fetch_device_by_id(&tx, &device_id)?.is_some() {
            return Err(internal("could not allocate a unique device_id"));
        }
        let preferred = if observation.display_name.is_some() {
            preferred
        } else {
            default_display_name(observation.transport, &device_id)
        };
        let display_name = unique_display_name(&tx, &preferred, None)?;
        let generation = i64::try_from(observation.generation).unwrap_or(i64::MAX);
        tx.execute(
            "INSERT INTO devices
             (device_id, identity_key, transport, identity_source, confidence, public_key,
              tunnel_addr, source_ip, display_name, notes, status, network, generation,
              instance_id, first_seen_at_ms, last_seen_at_ms, last_session_at_ms,
              session_count, revoked_at_ms, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, '', 'active', ?10, ?11, ?12,
                     ?13, ?13, ?13, 1, NULL, ?13, ?13)",
            params![
                device_id,
                observation.identity_key,
                observation.transport.as_str(),
                observation.identity_source,
                observation.confidence,
                observation.public_key,
                observation.tunnel_addr.map(|ip| ip.to_string()),
                observation.source_ip.map(|ip| ip.to_string()),
                display_name,
                observation.network,
                generation,
                observation.instance_id,
                now_ms,
            ],
        )
        .map_err(db_error)?;
        let record = fetch_device_by_id(&tx, &device_id)?
            .ok_or_else(|| internal("new device was not persisted"))?;
        tx.commit().map_err(db_error)?;
        Ok(DeviceResolution::Active(record))
    }

    pub fn get_device(&self, device_id: &str) -> Result<Option<DeviceRecord>, CoreError> {
        self.ensure_active()?;
        let conn = lock_registry(&self.conn)?;
        fetch_device_by_id(&conn, device_id)
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceRecord>, CoreError> {
        self.ensure_active()?;
        let conn = lock_registry(&self.conn)?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {DEVICE_COLUMNS} FROM devices ORDER BY last_seen_at_ms DESC, device_id"
            ))
            .map_err(db_error)?;
        let rows = stmt.query_map([], map_device).map_err(db_error)?;
        let mut devices = Vec::new();
        for row in rows {
            devices.push(row.map_err(db_error)?);
        }
        Ok(devices)
    }

    /// List devices from the persistent registry without opening an Engine
    /// worker, migrating schema, or taking a profile lease. Used by the
    /// privileged helper and the desktop app to capture/verify an immutable
    /// live registry snapshot before a gateway start. The database is opened
    /// read-only; missing/corrupt/locked databases fail closed.
    pub fn list_devices_read_only(path: &Path) -> Result<Vec<DeviceRecord>, CoreError> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_error)?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {DEVICE_COLUMNS} FROM devices ORDER BY last_seen_at_ms DESC, device_id"
            ))
            .map_err(db_error)?;
        let rows = stmt.query_map([], map_device).map_err(db_error)?;
        let mut devices = Vec::new();
        for row in rows {
            devices.push(row.map_err(db_error)?);
        }
        Ok(devices)
    }

    pub fn rename_device(
        &self,
        device_id: &str,
        new_display_name: &str,
        notes: Option<&str>,
    ) -> Result<DeviceRecord, CoreError> {
        self.ensure_active()?;
        let display_name = normalize_display_name(new_display_name)?;
        let notes = notes.map(validate_notes).transpose()?;
        let mut conn = lock_registry(&self.conn)?;
        let tx = conn.transaction().map_err(db_error)?;
        let existing =
            fetch_device_by_id(&tx, device_id)?.ok_or_else(|| CoreError::DeviceNotFound {
                device_id: device_id.to_string(),
            })?;
        let conflict: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM devices WHERE display_name = ?1 AND device_id <> ?2",
                params![display_name, device_id],
                |row| row.get(0),
            )
            .map_err(db_error)?;
        if conflict != 0 {
            return Err(CoreError::DisplayNameConflict { display_name });
        }
        let notes = notes.unwrap_or(existing.notes);
        let now = now_ms();
        tx.execute(
            "UPDATE devices SET display_name = ?1, notes = ?2, updated_at_ms = ?3 WHERE device_id = ?4",
            params![display_name, notes, now, device_id],
        )
        .map_err(db_error)?;
        let updated = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| internal("device not found after rename"))?;
        tx.commit().map_err(db_error)?;
        Ok(updated)
    }

    pub fn revoke_device(&self, device_id: &str) -> Result<DeviceRecord, CoreError> {
        self.ensure_active()?;
        let mut conn = lock_registry(&self.conn)?;
        let tx = conn.transaction().map_err(db_error)?;
        let existing =
            fetch_device_by_id(&tx, device_id)?.ok_or_else(|| CoreError::DeviceNotFound {
                device_id: device_id.to_string(),
            })?;
        if existing.status == DeviceStatus::Revoked {
            return Ok(existing);
        }
        let now = now_ms();
        tx.execute(
            "UPDATE devices SET status = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?1), updated_at_ms = ?1 WHERE device_id = ?2",
            params![now, device_id],
        )
        .map_err(db_error)?;
        let updated = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| internal("device not found after revoke"))?;
        tx.commit().map_err(db_error)?;
        Ok(updated)
    }

    /// Explicit delete: remove the registry row and unlink historical requests.
    /// Revocation is preferred when history must remain attributable.
    pub fn delete_device(&self, device_id: &str) -> Result<bool, CoreError> {
        self.ensure_active()?;
        let mut conn = lock_registry(&self.conn)?;
        let tx = conn.transaction().map_err(db_error)?;
        let rows = tx
            .execute(
                "DELETE FROM devices WHERE device_id = ?1",
                params![device_id],
            )
            .map_err(db_error)?;
        if rows == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE requests SET device_id = NULL WHERE device_id = ?1",
            params![device_id],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(true)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Captured, Store};
    use proxybot_core::ListFilter;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDb {
        path: PathBuf,
    }

    impl TempDb {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-device-registry-{label}-{}-{}.sqlite",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_file(&path);
            Self { path }
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
            }
        }
    }

    fn wg_observation(
        public_key: &str,
        tunnel: &str,
        display_name: Option<&str>,
        network: &str,
        generation: u64,
        instance_id: &str,
    ) -> PeerObservation {
        PeerObservation {
            transport: DeviceTransport::WireGuard,
            identity_source: IdentitySource::WireGuardPeer,
            confidence: Confidence::Confirmed,
            peer: ObservedPeer::WireGuardPeer {
                transport_peer_id: public_key.into(),
                tunnel_addr: tunnel.parse().unwrap(),
                display_name: display_name.map(str::to_string),
            },
            network: network.into(),
            generation,
            instance_id: instance_id.into(),
        }
    }

    fn tun_observation(
        client_ip: &str,
        display_name: Option<&str>,
        network: &str,
        generation: u64,
        instance_id: &str,
    ) -> PeerObservation {
        PeerObservation {
            transport: DeviceTransport::SingBox,
            identity_source: IdentitySource::TunSourceIp,
            confidence: Confidence::Inferred,
            peer: ObservedPeer::TunSourceIp {
                client_ip: client_ip.parse().unwrap(),
                display_name: display_name.map(str::to_string),
            },
            network: network.into(),
            generation,
            instance_id: instance_id.into(),
        }
    }

    fn unknown_observation() -> PeerObservation {
        PeerObservation {
            transport: DeviceTransport::SingBox,
            identity_source: IdentitySource::Unknown,
            confidence: Confidence::Unknown,
            peer: ObservedPeer::Unknown,
            network: "net-a".into(),
            generation: 1,
            instance_id: "gw-1".into(),
        }
    }

    fn captured(device_id: &str, path: &str) -> Captured {
        Captured {
            ts_ms: now_ms(),
            client_ip: Some("10.7.0.2".into()),
            source_type: "gateway".into(),
            peer_ip: Some("127.0.0.1".into()),
            device_id: Some(device_id.into()),
            connection_id: Some("conn".into()),
            identity_source: "wireguard_peer".into(),
            confidence: "confirmed".into(),
            scheme: "https".into(),
            method: "GET".into(),
            host: "example.test".into(),
            path: path.into(),
            status: Some(200),
            duration_ms: Some(1),
            app: None,
            app_source: None,
            req_headers: Vec::new(),
            req_body: None,
            req_truncated: false,
            req_body_state: "none".into(),
            resp_headers: Vec::new(),
            resp_body: None,
            resp_truncated: false,
            content_type: None,
            error: None,
        }
    }

    #[test]
    fn confirmed_identity_is_keyed_by_public_key_and_survives_restart() {
        let db = TempDb::new("wg-stable");
        let now = now_ms();
        let a = wg_observation(
            "public-key-a",
            "10.7.0.2",
            Some("Phone A"),
            "en0/net-a",
            10,
            "gw-1",
        );
        let b = wg_observation(
            "public-key-b",
            "10.7.0.2",
            Some("Phone A"),
            "en0/net-a",
            10,
            "gw-1",
        );
        let store = Store::open(&db.path).unwrap();
        let registry = store.device_registry();
        let DeviceResolution::Active(first) = registry.observe_verified(&a, now).unwrap() else {
            panic!("wireguard peer must be registered");
        };
        assert_eq!(first.transport, DeviceTransport::WireGuard);
        assert_eq!(first.identity_source, "wireguard_peer");
        assert_eq!(first.confidence, "confirmed");
        assert_eq!(first.public_key.as_deref(), Some("public-key-a"));
        assert_eq!(first.tunnel_addr, Some("10.7.0.2".parse().unwrap()));
        assert_eq!(first.generation, Some(10));
        assert_eq!(first.network.as_deref(), Some("en0/net-a"));

        // Same key with a different tunnel address remains the same device.
        let moved = wg_observation("public-key-a", "10.7.0.99", None, "en0/net-a", 10, "gw-1");
        let DeviceResolution::Active(moved_record) =
            registry.observe_observation(&moved, now + 1).unwrap()
        else {
            panic!("active key must resolve");
        };
        assert_eq!(moved_record.device_id, first.device_id);
        assert_eq!(moved_record.tunnel_addr, Some("10.7.0.99".parse().unwrap()));
        assert_eq!(moved_record.session_count, 2);
        assert_eq!(moved_record.display_name, "Phone A");

        // Same tunnel address with a different public key is a different device.
        let DeviceResolution::Active(second) = registry.observe_observation(&b, now + 1).unwrap()
        else {
            panic!("second peer must be registered");
        };
        assert_ne!(second.device_id, first.device_id);
        assert_ne!(
            second.display_name, first.display_name,
            "duplicate labels are disambiguated"
        );
        assert_eq!(second.transport, DeviceTransport::WireGuard);
        assert_eq!(second.confidence, "confirmed");

        // User rename and notes persist across a full Store reopen.
        let renamed = registry
            .rename_device(&first.device_id, "My Phone", Some("owner device"))
            .unwrap();
        assert_eq!(renamed.display_name, "My Phone");
        assert_eq!(renamed.notes, "owner device");
        let conflict = registry
            .rename_device(&second.device_id, "My Phone", None)
            .unwrap_err();
        assert!(matches!(
            conflict,
            CoreError::DisplayNameConflict { ref display_name } if display_name == "My Phone"
        ));
        assert_eq!(conflict.kind(), proxybot_core::CoreErrorKind::Conflict);
        drop(registry);
        drop(store);
        let reopened = Store::open(&db.path).unwrap();
        let reopened_registry = reopened.device_registry();
        let persisted = reopened_registry
            .get_device(&first.device_id)
            .unwrap()
            .unwrap();
        assert_eq!(persisted.display_name, "My Phone");
        assert_eq!(persisted.notes, "owner device");
        assert_eq!(persisted.session_count, 2);
        assert_eq!(reopened_registry.list_devices().unwrap().len(), 2);
        // A WireGuard key stays stable across a new network generation.
        let new_generation =
            wg_observation("public-key-a", "10.7.0.2", None, "en1/net-b", 47, "gw-2");
        let DeviceResolution::Active(again) = reopened_registry
            .observe_observation(&new_generation, now + 2)
            .unwrap()
        else {
            panic!("wireguard key identity survives network generation change");
        };
        assert_eq!(again.device_id, first.device_id);
        assert_eq!(again.generation, Some(47));
        assert_eq!(again.network.as_deref(), Some("en1/net-b"));
    }

    #[test]
    fn tun_is_inferred_and_reused_ip_in_new_generation_is_a_new_device() {
        let db = TempDb::new("tun-generation");
        let now = now_ms();
        let first = tun_observation("192.168.3.10", Some("TUN"), "net-a", 1, "gw-1");
        let second_gen = tun_observation("192.168.3.10", Some("TUN"), "net-a", 2, "gw-1");
        let reopened_gen = tun_observation("192.168.3.10", Some("TUN"), "net-a", 2, "gw-2");
        let store = Store::open(&db.path).unwrap();
        let registry = store.device_registry();
        let DeviceResolution::Active(a) = registry.observe_observation(&first, now).unwrap() else {
            panic!("TUN inference must be registered");
        };
        assert_eq!(a.transport, DeviceTransport::SingBox);
        assert_eq!(a.identity_source, "tun_source_ip");
        assert_eq!(a.confidence, "inferred");
        assert_eq!(a.public_key, None);
        assert_eq!(a.tunnel_addr, None);
        assert_eq!(a.source_ip, Some("192.168.3.10".parse().unwrap()));

        let DeviceResolution::Active(same) = registry.observe_observation(&first, now + 1).unwrap()
        else {
            panic!("same inferred observation must resolve");
        };
        assert_eq!(same.device_id, a.device_id);
        assert_eq!(same.session_count, 2);

        let DeviceResolution::Active(next_generation) =
            registry.observe_observation(&second_gen, now + 2).unwrap()
        else {
            panic!("new generation must register");
        };
        let DeviceResolution::Active(new_instance) = registry
            .observe_observation(&reopened_gen, now + 2)
            .unwrap()
        else {
            panic!("new instance must register");
        };
        assert_ne!(next_generation.device_id, a.device_id);
        assert_ne!(new_instance.device_id, a.device_id);
        assert_ne!(new_instance.device_id, next_generation.device_id);
        assert_eq!(next_generation.confidence, "inferred");
        assert_eq!(new_instance.generation, Some(2));
        assert_eq!(registry.list_devices().unwrap().len(), 3);
    }

    #[test]
    fn revoke_blocks_registry_resolution_delete_unlinks_history_and_unknown_has_no_device() {
        let db = TempDb::new("revoke-delete");
        let now = now_ms();
        let verified = wg_observation("key-revoke", "10.7.0.4", None, "net-a", 1, "gw-1");
        let unknown = unknown_observation();
        let store = Store::open(&db.path).unwrap();
        let registry = store.device_registry();
        assert_eq!(
            registry.observe_observation(&unknown, now).unwrap(),
            DeviceResolution::Unknown
        );
        assert!(registry.list_devices().unwrap().is_empty());
        let DeviceResolution::Active(device) =
            registry.observe_observation(&verified, now).unwrap()
        else {
            panic!("device must be active");
        };
        let summary = store.insert(&captured(&device.device_id, "/keep")).unwrap();
        assert_eq!(
            summary.device_id.as_deref(),
            Some(device.device_id.as_str())
        );
        let groups = store.sources().unwrap();
        assert!(groups
            .sources
            .iter()
            .any(|source| source.device_id.as_deref() == Some(device.device_id.as_str())));
        let revoked = registry.revoke_device(&device.device_id).unwrap();
        assert_eq!(revoked.status, DeviceStatus::Revoked);
        assert!(revoked.revoked_at_ms.is_some());
        assert_eq!(
            registry.observe_observation(&verified, now + 1).unwrap(),
            DeviceResolution::Revoked(revoked)
        );
        // Existing history stays attributable after revocation.
        assert_eq!(
            store.detail(summary.id).unwrap().unwrap().summary.device_id,
            Some(device.device_id.clone())
        );
        assert!(registry.delete_device(&device.device_id).unwrap());
        assert!(registry.get_device(&device.device_id).unwrap().is_none());
        assert!(registry.list_devices().unwrap().is_empty());
        let missing = registry
            .rename_device(&device.device_id, "missing", None)
            .unwrap_err();
        assert!(matches!(
            missing,
            CoreError::DeviceNotFound { device_id } if device_id == device.device_id
        ));
        assert_eq!(
            store.detail(summary.id).unwrap().unwrap().summary.device_id,
            None
        );
        assert!(!registry.delete_device(&device.device_id).unwrap());
    }

    #[test]
    fn legacy_database_without_device_tables_migrates_and_keeps_old_requests() {
        let db = TempDb::new("legacy-migration");
        let legacy = Connection::open(&db.path).unwrap();
        legacy
            .execute_batch(
                r#"
                CREATE TABLE requests (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    client_ip TEXT,
                    source_type TEXT NOT NULL DEFAULT 'local_proxy',
                    peer_ip TEXT,
                    connection_id TEXT,
                    identity_source TEXT NOT NULL DEFAULT 'unknown',
                    confidence TEXT NOT NULL DEFAULT 'unknown',
                    scheme TEXT NOT NULL,
                    method TEXT NOT NULL,
                    host TEXT NOT NULL,
                    path TEXT NOT NULL,
                    status INTEGER,
                    duration_ms INTEGER,
                    app TEXT,
                    app_source TEXT,
                    req_headers TEXT NOT NULL,
                    req_body BLOB,
                    req_truncated INTEGER NOT NULL DEFAULT 0,
                    resp_headers TEXT NOT NULL,
                    resp_body BLOB,
                    resp_truncated INTEGER NOT NULL DEFAULT 0,
                    content_type TEXT,
                    error TEXT
                );
                INSERT INTO requests (ts, source_type, client_ip, identity_source, confidence,
                    scheme, method, host, path, req_headers, resp_headers)
                VALUES (100, 'gateway', '192.168.3.10', 'tun_source_ip', 'inferred',
                    'http', 'GET', 'legacy.test', '/old', '[]', '[]');
                "#,
            )
            .unwrap();
        drop(legacy);
        let store = Store::open(&db.path).unwrap();
        let rows = store.list(&ListFilter::default()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].identity_source, "tun_source_ip");
        assert_eq!(rows[0].confidence, "inferred");
        assert_eq!(rows[0].device_id, None);
        assert!(store.device_registry().list_devices().unwrap().is_empty());
        let table_count: i64 = {
            let conn = Connection::open(&db.path).unwrap();
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'devices'",
                [],
                |row| row.get(0),
            )
            .unwrap()
        };
        assert_eq!(table_count, 1);
    }
}
