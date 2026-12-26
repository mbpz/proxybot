//! Persistent, SQLite-backed device identity registry (GW-R6 / MIN-21).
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

use crate::gateway_handoff::{
    HandoffConfidence, HandoffIdentitySource, HandoffPeer, HandoffTransport, VerifiedHandoff,
};
use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

pub const MAX_DISPLAY_NAME_CHARS: usize = 64;
pub const MAX_NOTES_CHARS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceTransport {
    SingBox,
    WireGuard,
}

impl DeviceTransport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "singbox",
            Self::WireGuard => "wireguard",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "singbox" => Some(Self::SingBox),
            "wireguard" => Some(Self::WireGuard),
            _ => None,
        }
    }

    fn from_handoff(transport: HandoffTransport) -> Self {
        match transport {
            HandoffTransport::SingBox => Self::SingBox,
            HandoffTransport::WireGuard => Self::WireGuard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Active,
    Revoked,
}

impl DeviceStatus {
    fn from_str(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "revoked" => Some(Self::Revoked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub device_id: String,
    pub transport: DeviceTransport,
    pub identity_source: String,
    pub confidence: String,
    pub public_key: Option<String>,
    pub tunnel_addr: Option<IpAddr>,
    pub source_ip: Option<IpAddr>,
    pub display_name: String,
    pub notes: String,
    pub status: DeviceStatus,
    pub network: Option<String>,
    pub generation: Option<u64>,
    pub instance_id: Option<String>,
    pub first_seen_at_ms: i64,
    pub last_seen_at_ms: i64,
    pub last_session_at_ms: Option<i64>,
    pub session_count: u64,
    pub revoked_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceResolution {
    Active(DeviceRecord),
    Revoked(DeviceRecord),
    Unknown,
}

#[derive(Clone)]
pub struct DeviceRegistry {
    conn: Arc<Mutex<Connection>>,
}

const DEVICE_COLUMNS: &str = "device_id, transport, identity_source, confidence, public_key, tunnel_addr, source_ip, \
     display_name, notes, status, network, generation, instance_id, first_seen_at_ms, \
     last_seen_at_ms, last_session_at_ms, session_count, revoked_at_ms, created_at_ms, updated_at_ms";

/// Additive migration called by `Store::open` for both new and legacy DBs.
pub(crate) fn migrate(conn: &Connection) -> Result<()> {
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
    let transport = DeviceTransport::from_str(&transport_raw).ok_or_else(|| {
        conversion_error(1, format!("invalid device transport {transport_raw:?}"))
    })?;
    let status_raw: String = row.get(9)?;
    let status = DeviceStatus::from_str(&status_raw)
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

fn normalize_display_name(value: &str) -> Result<String> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS
        || trimmed.chars().any(|c| c.is_control())
    {
        bail!("display name must be 1..={MAX_DISPLAY_NAME_CHARS} non-control characters");
    }
    Ok(trimmed.to_string())
}

fn validate_notes(value: &str) -> Result<String> {
    if value.chars().count() > MAX_NOTES_CHARS || value.contains('\0') {
        bail!("notes must be at most {MAX_NOTES_CHARS} characters and contain no NUL");
    }
    Ok(value.to_string())
}

fn key_part(value: &str) -> String {
    format!("{}:{}", value.len(), value)
}

fn wireguard_identity_key(public_key: &str) -> String {
    format!("wireguard:{}", key_part(public_key))
}

fn tun_identity_key(
    network: &str,
    instance_id: &str,
    generation: u64,
    source_ip: IpAddr,
) -> String {
    format!(
        "singbox:tun:{}:{}:{}:{}",
        key_part(network),
        key_part(instance_id),
        generation,
        source_ip
    )
}

fn generate_device_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    aws_lc_rs::rand::fill(&mut bytes[..]).map_err(|_| anyhow!("OS random generation failed"))?;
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
) -> Result<String> {
    let base = normalize_display_name(preferred)?;
    let mut suffix = 2u32;
    let mut candidate = base.clone();
    loop {
        let exists: i64 = match exclude_device_id {
            Some(device_id) => tx.query_row(
                "SELECT COUNT(*) FROM devices WHERE display_name = ?1 AND device_id <> ?2",
                params![candidate, device_id],
                |row| row.get(0),
            )?,
            None => tx.query_row(
                "SELECT COUNT(*) FROM devices WHERE display_name = ?1",
                params![candidate],
                |row| row.get(0),
            )?,
        };
        if exists == 0 {
            return Ok(candidate);
        }
        if suffix == u32::MAX {
            bail!("could not allocate a unique display name");
        }
        let suffix_text = format!(" ({suffix})");
        let max_base = MAX_DISPLAY_NAME_CHARS.saturating_sub(suffix_text.chars().count());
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

fn fetch_device_by_id(conn: &Connection, device_id: &str) -> Result<Option<DeviceRecord>> {
    Ok(conn
        .query_row(
            &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE device_id = ?1"),
            params![device_id],
            map_device,
        )
        .optional()?)
}

fn fetch_device_by_identity(conn: &Connection, identity_key: &str) -> Result<Option<DeviceRecord>> {
    Ok(conn
        .query_row(
            &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE identity_key = ?1"),
            params![identity_key],
            map_device,
        )
        .optional()?)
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
        Self { conn }
    }

    /// Resolve a verified gateway handoff to a stable device row. This is the
    /// only admission point for registry entries; it never guesses an
    /// association from time, host, domain, port or socket reuse.
    pub fn observe_verified(
        &self,
        verified: &VerifiedHandoff,
        now_ms: i64,
    ) -> Result<DeviceResolution> {
        let now_ms = now_ms.max(1);
        let display_name = verified.display_name();
        let observation = match verified.peer() {
            HandoffPeer::Unknown => return Ok(DeviceResolution::Unknown),
            HandoffPeer::WireGuardPeer {
                transport_peer_id,
                tunnel_addr,
                ..
            } => Observation {
                transport: DeviceTransport::from_handoff(verified.transport()),
                identity_key: wireguard_identity_key(transport_peer_id),
                identity_source: HandoffIdentitySource::WireGuardPeer.as_str(),
                confidence: HandoffConfidence::TransportConfirmed.as_str(),
                public_key: Some(transport_peer_id.as_str()),
                tunnel_addr: Some(*tunnel_addr),
                source_ip: None,
                network: verified.network(),
                generation: verified.generation(),
                instance_id: verified.instance_id(),
                display_name,
            },
            HandoffPeer::TunSourceIp { client_ip, .. } => Observation {
                transport: DeviceTransport::SingBox,
                identity_key: tun_identity_key(
                    verified.network(),
                    verified.instance_id(),
                    verified.generation(),
                    *client_ip,
                ),
                identity_source: HandoffIdentitySource::TunSourceIp.as_str(),
                confidence: HandoffConfidence::Inferred.as_str(),
                public_key: None,
                tunnel_addr: None,
                source_ip: Some(*client_ip),
                network: verified.network(),
                generation: verified.generation(),
                instance_id: verified.instance_id(),
                display_name,
            },
        };
        self.observe(&observation, now_ms)
    }

    fn observe(&self, observation: &Observation<'_>, now_ms: i64) -> Result<DeviceResolution> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        let tx = conn.transaction()?;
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
            )?;
            let updated = fetch_device_by_id(&tx, &existing.device_id)?
                .ok_or_else(|| anyhow!("device disappeared while updating"))?;
            tx.commit()?;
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
            bail!("could not allocate a unique device_id");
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
        )?;
        let record = fetch_device_by_id(&tx, &device_id)?
            .ok_or_else(|| anyhow!("new device was not persisted"))?;
        tx.commit()?;
        Ok(DeviceResolution::Active(record))
    }

    pub fn get_device(&self, device_id: &str) -> Result<Option<DeviceRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        fetch_device_by_id(&conn, device_id)
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        let mut stmt = conn.prepare(&format!(
            "SELECT {DEVICE_COLUMNS} FROM devices ORDER BY last_seen_at_ms DESC, device_id"
        ))?;
        let rows = stmt.query_map([], map_device)?;
        let mut devices = Vec::new();
        for row in rows {
            devices.push(row?);
        }
        Ok(devices)
    }

    pub fn rename_device(
        &self,
        device_id: &str,
        new_display_name: &str,
        notes: Option<&str>,
    ) -> Result<DeviceRecord> {
        let display_name = normalize_display_name(new_display_name)?;
        let notes = notes.map(validate_notes).transpose()?;
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        let tx = conn.transaction()?;
        let existing = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| anyhow!("device not found: {device_id}"))?;
        let conflict: i64 = tx.query_row(
            "SELECT COUNT(*) FROM devices WHERE display_name = ?1 AND device_id <> ?2",
            params![display_name, device_id],
            |row| row.get(0),
        )?;
        if conflict != 0 {
            bail!("display name already in use: {display_name}");
        }
        let notes = notes.unwrap_or(existing.notes);
        let now = now_ms();
        tx.execute(
            "UPDATE devices SET display_name = ?1, notes = ?2, updated_at_ms = ?3 WHERE device_id = ?4",
            params![display_name, notes, now, device_id],
        )?;
        let updated = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| anyhow!("device not found after rename"))?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn revoke_device(&self, device_id: &str) -> Result<DeviceRecord> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        let tx = conn.transaction()?;
        let existing = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| anyhow!("device not found: {device_id}"))?;
        if existing.status == DeviceStatus::Revoked {
            return Ok(existing);
        }
        let now = now_ms();
        tx.execute(
            "UPDATE devices SET status = 'revoked', revoked_at_ms = COALESCE(revoked_at_ms, ?1), updated_at_ms = ?1 WHERE device_id = ?2",
            params![now, device_id],
        )?;
        let updated = fetch_device_by_id(&tx, device_id)?
            .ok_or_else(|| anyhow!("device not found after revoke"))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Explicit delete: remove the registry row and unlink historical requests.
    /// Revocation is preferred when history must remain attributable.
    pub fn delete_device(&self, device_id: &str) -> Result<bool> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("device registry lock poisoned"))?;
        let tx = conn.transaction()?;
        let rows = tx.execute(
            "DELETE FROM devices WHERE device_id = ?1",
            params![device_id],
        )?;
        if rows == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE requests SET device_id = NULL WHERE device_id = ?1",
            params![device_id],
        )?;
        tx.commit()?;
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
    use crate::gateway_handoff::HandoffSigner;
    use crate::store::{Captured, Store};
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
        let signer = HandoffSigner::generate_instance_lifetime("gw-1", 10, "en0/net-a").unwrap();
        let now = now_ms();
        let a = signer
            .issue_verified(
                HandoffPeer::wireguard_peer(
                    "public-key-a",
                    "10.7.0.2".parse().unwrap(),
                    Some("Phone A".into()),
                ),
                now,
            )
            .unwrap();
        let b = signer
            .issue_verified(
                HandoffPeer::wireguard_peer(
                    "public-key-b",
                    "10.7.0.2".parse().unwrap(),
                    Some("Phone A".into()),
                ),
                now,
            )
            .unwrap();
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
        let moved = signer
            .issue_verified(
                HandoffPeer::wireguard_peer("public-key-a", "10.7.0.99".parse().unwrap(), None),
                now + 1,
            )
            .unwrap();
        let DeviceResolution::Active(moved_record) =
            registry.observe_verified(&moved, now + 1).unwrap()
        else {
            panic!("active key must resolve");
        };
        assert_eq!(moved_record.device_id, first.device_id);
        assert_eq!(moved_record.tunnel_addr, Some("10.7.0.99".parse().unwrap()));
        assert_eq!(moved_record.session_count, 2);
        assert_eq!(moved_record.display_name, "Phone A");

        // Same tunnel address with a different public key is a different device.
        let DeviceResolution::Active(second) = registry.observe_verified(&b, now + 1).unwrap()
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
        assert!(registry
            .rename_device(&second.device_id, "My Phone", None)
            .is_err());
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
        let another_signer =
            HandoffSigner::generate_instance_lifetime("gw-2", 47, "en1/net-b").unwrap();
        let new_generation = another_signer
            .issue_verified(
                HandoffPeer::wireguard_peer("public-key-a", "10.7.0.2".parse().unwrap(), None),
                now + 2,
            )
            .unwrap();
        let DeviceResolution::Active(again) = reopened_registry
            .observe_verified(&new_generation, now + 2)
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
        let signer = HandoffSigner::generate_instance_lifetime("gw-1", 1, "net-a").unwrap();
        let now = now_ms();
        let first = signer
            .issue_verified(
                HandoffPeer::tun_source_ip("192.168.3.10".parse().unwrap(), Some("TUN".into())),
                now,
            )
            .unwrap();
        let second_gen = HandoffSigner::generate_instance_lifetime("gw-1", 2, "net-a")
            .unwrap()
            .issue_verified(
                HandoffPeer::tun_source_ip("192.168.3.10".parse().unwrap(), Some("TUN".into())),
                now,
            )
            .unwrap();
        let reopened_gen = HandoffSigner::generate_instance_lifetime("gw-2", 2, "net-a")
            .unwrap()
            .issue_verified(
                HandoffPeer::tun_source_ip("192.168.3.10".parse().unwrap(), Some("TUN".into())),
                now,
            )
            .unwrap();
        let store = Store::open(&db.path).unwrap();
        let registry = store.device_registry();
        let DeviceResolution::Active(a) = registry.observe_verified(&first, now).unwrap() else {
            panic!("TUN inference must be registered");
        };
        assert_eq!(a.transport, DeviceTransport::SingBox);
        assert_eq!(a.identity_source, "tun_source_ip");
        assert_eq!(a.confidence, "inferred");
        assert_eq!(a.public_key, None);
        assert_eq!(a.tunnel_addr, None);
        assert_eq!(a.source_ip, Some("192.168.3.10".parse().unwrap()));

        let DeviceResolution::Active(same) = registry.observe_verified(&first, now + 1).unwrap()
        else {
            panic!("same inferred observation must resolve");
        };
        assert_eq!(same.device_id, a.device_id);
        assert_eq!(same.session_count, 2);

        let DeviceResolution::Active(next_generation) =
            registry.observe_verified(&second_gen, now + 2).unwrap()
        else {
            panic!("new generation must register");
        };
        let DeviceResolution::Active(new_instance) =
            registry.observe_verified(&reopened_gen, now + 2).unwrap()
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
        let signer = HandoffSigner::generate_instance_lifetime("gw-1", 1, "net-a").unwrap();
        let now = now_ms();
        let verified = signer
            .issue_verified(
                HandoffPeer::wireguard_peer("key-revoke", "10.7.0.4".parse().unwrap(), None),
                now,
            )
            .unwrap();
        let unknown = signer.issue_verified(HandoffPeer::Unknown, now).unwrap();
        let store = Store::open(&db.path).unwrap();
        let registry = store.device_registry();
        assert_eq!(
            registry.observe_verified(&unknown, now).unwrap(),
            DeviceResolution::Unknown
        );
        assert!(registry.list_devices().unwrap().is_empty());
        let DeviceResolution::Active(device) = registry.observe_verified(&verified, now).unwrap()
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
            registry.observe_verified(&verified, now + 1).unwrap(),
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
        let rows = store.list(&crate::store::ListFilter::default()).unwrap();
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
