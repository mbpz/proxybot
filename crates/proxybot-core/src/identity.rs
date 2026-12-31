//! Identity and device-registry domain types.
//!
//! Identity is transport-owned evidence, not application login identity:
//! WireGuard peers are keyed by their transport-confirmed public key, TUN
//! peers are inferred source IPs scoped to a gateway network generation, and
//! unknown handoffs never get a device. The Lite implementation persists
//! `identity_source` and `confidence` as strings; these enums are their typed
//! contract and serialize to those exact strings.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

pub const MAX_DISPLAY_NAME_CHARS: usize = 64;
pub const MAX_NOTES_CHARS: usize = 1024;

/// The evidence that established a peer's identity. Serializes to the exact
/// `identity_source` strings stored by Lite (`unknown`, `tun_source_ip`,
/// `wireguard_peer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentitySource {
    Unknown,
    TunSourceIp,
    #[serde(rename = "wireguard_peer")]
    WireGuardPeer,
}

impl IdentitySource {
    pub const ALL: [Self; 3] = [Self::Unknown, Self::TunSourceIp, Self::WireGuardPeer];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::TunSourceIp => "tun_source_ip",
            Self::WireGuardPeer => "wireguard_peer",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.as_str() == value)
    }
}

/// Confidence in the identity. Serializes to Lite's persisted/API strings
/// (`unknown`, `inferred`, `confirmed` — not `transport_confirmed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Unknown,
    Inferred,
    Confirmed,
}

impl Confidence {
    pub const ALL: [Self; 3] = [Self::Unknown, Self::Inferred, Self::Confirmed];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Inferred => "inferred",
            Self::Confirmed => "confirmed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|item| item.as_str() == value)
    }
}

/// Transport-level identity carried by a Gateway snapshot peer.
///
/// Like Lite's `gateway_transport::PeerIdentity`, serde spells this
/// `inferred_source_ip` / `transport_confirmed` in snapshot JSON, while
/// [`Self::as_str`] is the short UI string (`inferred` / `confirmed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerIdentity {
    Unknown,
    InferredSourceIp,
    TransportConfirmed,
}

impl PeerIdentity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::InferredSourceIp => "inferred",
            Self::TransportConfirmed => "confirmed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceTransport {
    SingBox,
    WireGuard,
}

impl DeviceTransport {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "singbox",
            Self::WireGuard => "wireguard",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "singbox" => Some(Self::SingBox),
            "wireguard" => Some(Self::WireGuard),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceStatus {
    Active,
    Revoked,
}

impl DeviceStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "revoked" => Some(Self::Revoked),
            _ => None,
        }
    }
}

/// Persisted device row returned by `/api/registry/devices`.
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

impl DeviceRecord {
    pub fn identity_source_typed(&self) -> Option<IdentitySource> {
        IdentitySource::parse(&self.identity_source)
    }

    pub fn confidence_typed(&self) -> Option<Confidence> {
        Confidence::parse(&self.confidence)
    }

    pub fn is_revoked(&self) -> bool {
        self.status == DeviceStatus::Revoked
    }
}

/// The three outcomes of resolving observed traffic against the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceResolution {
    Active(DeviceRecord),
    Revoked(DeviceRecord),
    Unknown,
}

/// Validate/normalize a display name exactly as Lite does: trim, then require
/// 1..=64 non-control characters.
pub fn normalize_display_name(value: &str) -> Result<String, CoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(CoreError::InvalidDisplayName {
            message: format!(
                "display name must be 1..={MAX_DISPLAY_NAME_CHARS} non-control characters"
            ),
        });
    }
    Ok(trimmed.to_string())
}

/// Validate notes exactly as Lite does: at most 1024 characters, no NUL.
pub fn validate_notes(value: &str) -> Result<String, CoreError> {
    if value.chars().count() > MAX_NOTES_CHARS || value.contains('\0') {
        return Err(CoreError::InvalidNotes {
            message: format!(
                "notes must be at most {MAX_NOTES_CHARS} characters and contain no NUL"
            ),
        });
    }
    Ok(value.to_string())
}

fn key_part(value: &str) -> String {
    format!("{}:{}", value.len(), value)
}

/// Stable identity key for a transport-confirmed WireGuard public key.
/// Tunnel addresses are mutable metadata and are intentionally not part of it.
pub fn wireguard_identity_key(public_key: &str) -> String {
    format!("wireguard:{}", key_part(public_key))
}

/// Stable identity key for an inferred TUN source IP. The network, instance
/// and generation scope prevent a reused IP in a later generation from
/// silently merging with an older device.
pub fn tun_identity_key(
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
