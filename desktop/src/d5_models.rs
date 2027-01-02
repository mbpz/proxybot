//! PB2-D5 pure page models for Devices / Gateway / Setup.
//!
//! This module deliberately has no Rune, filesystem, SQLite, socket or bridge
//! dependency. D4/shared desktop wiring can later call these state machines and
//! the typed core/engine APIs; this phase only proves the data/confirmation/
//! secret-reveal semantics with deterministic render helpers and tests.
//!
//! Redaction boundary for the future shared adapter: `last_error` fields are
//! display strings only. Any future shared UI, diagnostics, toast/status or
//! BridgeError path MUST wrap them through the D3 `RedactedText`/`redact_text`
//! choke point before exposing or persisting them. This module does not claim
//! that shared wiring/redaction is connected in the current phase.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt;

use crate::doctor::{GatewayDoctorReport, availability_text, overall_text};
use proxybot_core::{
    CaCertificate, Confidence, DeviceRecord, DeviceStatus, DeviceTransport, GatewayControlRequest,
    GatewayCountersView, GatewayFlowCountersView, GatewayFlowEvidenceView, GatewayHealth,
    GatewayLifecycleView, GatewayPeerView, GatewayRecoveryView, GatewayTimelineEntry,
    GatewayUiStatus, SetupInfo, SourceGroups, SourceSummary, TransportId, TransportMaturity,
    normalize_display_name, validate_notes,
};
use proxybot_engine::PeerAdminCommand;
use proxybot_engine::gateway::wireguard_peer::{PeerDelivery, PeerStatus, PeerSummary};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5ModelError {
    ConfirmationRequired { action: String },
    ConfirmationMismatch,
    DeviceNotFound { device_id: String },
    UnknownDeviceNotEditable,
    InvalidDisplayName { message: String },
    InvalidNotes { message: String },
    PeerSecretNotRevealed,
    CaCertificateNotAvailable,
}

impl fmt::Display for D5ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfirmationRequired { action } => {
                write!(f, "explicit confirmation is required for {action}")
            }
            Self::ConfirmationMismatch => f.write_str("confirmation does not match this action"),
            Self::DeviceNotFound { device_id } => write!(f, "device not found: {device_id}"),
            Self::UnknownDeviceNotEditable => {
                f.write_str("unregistered unknown sources cannot be edited")
            }
            Self::InvalidDisplayName { message } | Self::InvalidNotes { message } => {
                f.write_str(message)
            }
            Self::PeerSecretNotRevealed => f.write_str("peer secret is not explicitly revealed"),
            Self::CaCertificateNotAvailable => f.write_str("CA certificate is not available"),
        }
    }
}

impl std::error::Error for D5ModelError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5DangerousAction {
    RevokeDevice { device_id: String },
    DeleteDevice { device_id: String },
    GatewayStart { transport: TransportId },
    GatewayStop { transport: TransportId },
    AddPeer { name: String },
    RevokePeer { peer_id: String },
    ReissuePeer { peer_id: String },
    RotatePeerKey { peer_id: String },
    RotateServer,
}

impl D5DangerousAction {
    pub fn label(&self) -> String {
        match self {
            Self::RevokeDevice { device_id } => format!("移除设备 {device_id}"),
            Self::DeleteDevice { device_id } => format!("删除设备记录 {device_id}"),
            Self::GatewayStart { transport } => match transport {
                TransportId::SingBox => "开始局域网透明网关".into(),
                TransportId::WireGuard => "开始 WireGuard 接入".into(),
            },
            Self::GatewayStop { transport } => match transport {
                TransportId::SingBox => "停止局域网透明网关".into(),
                TransportId::WireGuard => "停止 WireGuard 接入".into(),
            },
            Self::AddPeer { name } => format!("添加设备连接 {name}"),
            Self::RevokePeer { peer_id } => format!("移除设备连接 {peer_id}"),
            Self::ReissuePeer { peer_id } => format!("重新连接设备 {peer_id}"),
            Self::RotatePeerKey { peer_id } => format!("更新设备密钥 {peer_id}"),
            Self::RotateServer => "更新服务端密钥".into(),
        }
    }
}

/// Two-step confirmation state machine: request -> explicit confirm -> take.
/// Taking without confirmation or with a different action is rejected; cancel
/// clears both pending and confirmed state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct D5Confirmation {
    pending: Option<D5DangerousAction>,
    confirmed: bool,
}

impl D5Confirmation {
    pub fn request(&mut self, action: D5DangerousAction) {
        self.pending = Some(action);
        self.confirmed = false;
    }

    pub fn confirm(&mut self) -> bool {
        if self.pending.is_some() {
            self.confirmed = true;
            true
        } else {
            false
        }
    }

    pub fn cancel(&mut self) -> bool {
        let had = self.pending.take().is_some();
        self.confirmed = false;
        had
    }

    pub fn pending(&self) -> Option<&D5DangerousAction> {
        self.pending.as_ref()
    }

    pub fn is_confirmed(&self) -> bool {
        self.confirmed
    }

    /// Consume the pending action only when explicitly confirmed and matching.
    pub fn take(&mut self, expected: &D5DangerousAction) -> bool {
        if self.confirmed && self.pending.as_ref() == Some(expected) {
            self.pending = None;
            self.confirmed = false;
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEvidence {
    Confirmed,
    Inferred,
    Unknown,
}

impl DeviceEvidence {
    pub fn label(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed (WireGuard public key)",
            Self::Inferred => "inferred (TUN source IP)",
            Self::Unknown => "unknown",
        }
    }

    fn from_record(record: &DeviceRecord) -> Self {
        match (record.confidence_typed(), record.identity_source_typed()) {
            (Some(Confidence::Confirmed), Some(proxybot_core::IdentitySource::WireGuardPeer)) => {
                Self::Confirmed
            }
            (Some(Confidence::Inferred), Some(proxybot_core::IdentitySource::TunSourceIp)) => {
                Self::Inferred
            }
            _ if record.confidence == "confirmed" && record.identity_source == "wireguard_peer" => {
                Self::Confirmed
            }
            _ if record.confidence == "inferred" && record.identity_source == "tun_source_ip" => {
                Self::Inferred
            }
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFilter {
    All,
    Confirmed,
    Inferred,
    Unknown,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub id: String,
    pub display_name: String,
    pub transport: Option<DeviceTransport>,
    pub identity_source: String,
    pub confidence: Option<Confidence>,
    pub evidence: DeviceEvidence,
    pub revoked: bool,
    pub revoked_at_ms: Option<i64>,
    pub last_seen_at_ms: i64,
    pub session_count: u64,
    pub source_ip: Option<String>,
    pub tunnel_addr: Option<String>,
    pub registered: bool,
}

impl DeviceRow {
    fn from_record(record: &DeviceRecord) -> Self {
        Self {
            id: record.device_id.clone(),
            display_name: record.display_name.clone(),
            transport: Some(record.transport),
            identity_source: record.identity_source.clone(),
            confidence: record.confidence_typed(),
            evidence: DeviceEvidence::from_record(record),
            revoked: record.status == DeviceStatus::Revoked,
            revoked_at_ms: record.revoked_at_ms,
            last_seen_at_ms: record.last_seen_at_ms,
            session_count: record.session_count,
            source_ip: record.source_ip.map(|ip| ip.to_string()),
            tunnel_addr: record.tunnel_addr.map(|ip| ip.to_string()),
            registered: true,
        }
    }

    fn from_unknown_source(index: usize, source: &SourceSummary) -> Self {
        Self {
            id: format!("source:{index}:{}", source.source_type),
            display_name: "未识别来源".into(),
            transport: None,
            identity_source: "unknown".into(),
            confidence: Some(Confidence::Unknown),
            evidence: DeviceEvidence::Unknown,
            revoked: false,
            revoked_at_ms: None,
            last_seen_at_ms: source.last_ts,
            session_count: source.count.max(0) as u64,
            source_ip: source.client_ip.clone(),
            tunnel_addr: None,
            registered: false,
        }
    }

    fn matches(&self, filter: DeviceFilter) -> bool {
        match filter {
            DeviceFilter::All => true,
            DeviceFilter::Confirmed => self.evidence == DeviceEvidence::Confirmed,
            DeviceFilter::Inferred => self.evidence == DeviceEvidence::Inferred,
            DeviceFilter::Unknown => self.evidence == DeviceEvidence::Unknown,
            DeviceFilter::Revoked => self.revoked,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDetail {
    pub device_id: String,
    pub display_name: String,
    pub transport: DeviceTransport,
    pub identity_source: String,
    pub confidence: String,
    pub evidence: DeviceEvidence,
    pub status: DeviceStatus,
    pub public_key_present: bool,
    pub tunnel_addr: Option<String>,
    pub source_ip: Option<String>,
    pub notes: String,
    pub first_seen_at_ms: i64,
    pub last_seen_at_ms: i64,
    pub last_session_at_ms: Option<i64>,
    pub session_count: u64,
    pub revoked_at_ms: Option<i64>,
    pub network: Option<String>,
    pub generation: Option<u64>,
    pub instance_id: Option<String>,
}

impl DeviceDetail {
    fn from_record(record: &DeviceRecord) -> Self {
        Self {
            device_id: record.device_id.clone(),
            display_name: record.display_name.clone(),
            transport: record.transport,
            identity_source: record.identity_source.clone(),
            confidence: record.confidence.clone(),
            evidence: DeviceEvidence::from_record(record),
            status: record.status,
            public_key_present: record.public_key.is_some(),
            tunnel_addr: record.tunnel_addr.map(|ip| ip.to_string()),
            source_ip: record.source_ip.map(|ip| ip.to_string()),
            notes: record.notes.clone(),
            first_seen_at_ms: record.first_seen_at_ms,
            last_seen_at_ms: record.last_seen_at_ms,
            last_session_at_ms: record.last_session_at_ms,
            session_count: record.session_count,
            revoked_at_ms: record.revoked_at_ms,
            network: record.network.clone(),
            generation: record.generation,
            instance_id: record.instance_id.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5DeviceCommand {
    Rename {
        device_id: String,
        display_name: String,
        notes: Option<String>,
    },
    Revoke {
        device_id: String,
    },
    Delete {
        device_id: String,
    },
}

impl D5DeviceCommand {
    pub fn dangerous(&self) -> bool {
        matches!(self, Self::Revoke { .. } | Self::Delete { .. })
    }

    pub fn to_core_command(&self) -> proxybot_core::Command {
        match self {
            Self::Rename {
                device_id,
                display_name,
                notes,
            } => proxybot_core::Command::RenameDevice {
                device_id: device_id.clone(),
                display_name: display_name.clone(),
                notes: notes.clone(),
            },
            Self::Revoke { device_id } => proxybot_core::Command::RevokeDevice {
                device_id: device_id.clone(),
            },
            Self::Delete { device_id } => proxybot_core::Command::DeleteDevice {
                device_id: device_id.clone(),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct DevicesPage {
    rows: Vec<DeviceRow>,
    details: BTreeMap<String, DeviceDetail>,
    selected_id: Option<String>,
    filter: DeviceFilter,
    confirmation: D5Confirmation,
    unknown_source_count: i64,
    last_error: Option<String>,
}

impl DevicesPage {
    pub fn from_engine(records: &[DeviceRecord], sources: &SourceGroups) -> Self {
        let mut rows: Vec<DeviceRow> = records.iter().map(DeviceRow::from_record).collect();
        let mut details = BTreeMap::new();
        for record in records {
            details.insert(record.device_id.clone(), DeviceDetail::from_record(record));
        }
        let mut unknown_index = 0usize;
        for source in &sources.sources {
            if source.identity_source == "unknown"
                || (source.device_id.is_none() && source.confidence == "unknown")
            {
                rows.push(DeviceRow::from_unknown_source(unknown_index, source));
                unknown_index += 1;
            }
        }
        Self {
            rows,
            details,
            selected_id: None,
            filter: DeviceFilter::All,
            confirmation: D5Confirmation::default(),
            unknown_source_count: sources.unknown_count,
            last_error: None,
        }
    }

    pub fn rows(&self) -> &[DeviceRow] {
        &self.rows
    }

    pub fn unknown_source_count(&self) -> i64 {
        self.unknown_source_count
    }

    pub fn filter(&self) -> DeviceFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: DeviceFilter) {
        self.filter = filter;
    }

    pub fn filtered_rows(&self) -> Vec<&DeviceRow> {
        self.rows
            .iter()
            .filter(|row| row.matches(self.filter))
            .collect()
    }

    pub fn select(&mut self, device_id: &str) -> bool {
        if self.details.contains_key(device_id) {
            self.selected_id = Some(device_id.to_string());
            true
        } else {
            false
        }
    }

    pub fn detail(&self) -> Option<&DeviceDetail> {
        self.selected_id
            .as_deref()
            .and_then(|id| self.details.get(id))
    }

    pub fn pending_confirmation(&self) -> Option<&D5DangerousAction> {
        self.confirmation.pending()
    }

    pub fn request_confirmation(&mut self, action: D5DangerousAction) {
        self.confirmation.request(action);
    }

    pub fn confirm_confirmation(&mut self) -> bool {
        self.confirmation.confirm()
    }

    pub fn cancel_confirmation(&mut self) -> bool {
        self.confirmation.cancel()
    }

    fn registered_row(&self, device_id: &str) -> Option<&DeviceRow> {
        self.rows
            .iter()
            .find(|row| row.id == device_id && row.registered)
    }

    pub fn prepare_rename(
        &self,
        device_id: &str,
        display_name: &str,
        notes: Option<&str>,
    ) -> Result<D5DeviceCommand, D5ModelError> {
        if self.registered_row(device_id).is_none() {
            return Err(D5ModelError::DeviceNotFound {
                device_id: device_id.into(),
            });
        }
        let display_name = normalize_display_name(display_name).map_err(|error| {
            D5ModelError::InvalidDisplayName {
                message: error.to_string(),
            }
        })?;
        if let Some(notes) = notes {
            validate_notes(notes).map_err(|error| D5ModelError::InvalidNotes {
                message: error.to_string(),
            })?;
        }
        Ok(D5DeviceCommand::Rename {
            device_id: device_id.into(),
            display_name,
            notes: notes.map(str::to_string),
        })
    }

    pub fn revoke_device(&mut self, device_id: &str) -> Result<D5DeviceCommand, D5ModelError> {
        let action = D5DangerousAction::RevokeDevice {
            device_id: device_id.into(),
        };
        if self.confirmation.take(&action) {
            Ok(D5DeviceCommand::Revoke {
                device_id: device_id.into(),
            })
        } else {
            Err(D5ModelError::ConfirmationRequired {
                action: action.label(),
            })
        }
    }

    pub fn delete_device(&mut self, device_id: &str) -> Result<D5DeviceCommand, D5ModelError> {
        let action = D5DangerousAction::DeleteDevice {
            device_id: device_id.into(),
        };
        if self.confirmation.take(&action) {
            Ok(D5DeviceCommand::Delete {
                device_id: device_id.into(),
            })
        } else {
            Err(D5ModelError::ConfirmationRequired {
                action: action.label(),
            })
        }
    }

    /// Apply the engine's updated record only after a successful command.
    pub fn apply_updated(&mut self, record: &DeviceRecord) {
        let row = DeviceRow::from_record(record);
        if let Some(existing) = self.rows.iter_mut().find(|item| item.id == row.id) {
            *existing = row;
        } else {
            self.rows.push(row);
        }
        self.details
            .insert(record.device_id.clone(), DeviceDetail::from_record(record));
    }

    pub fn apply_deleted(&mut self, device_id: &str) -> bool {
        let before = self.rows.len();
        self.rows.retain(|row| row.id != device_id);
        self.details.remove(device_id);
        if self.selected_id.as_deref() == Some(device_id) {
            self.selected_id = None;
        }
        self.rows.len() != before
    }

    pub fn apply_error(&mut self, message: impl Into<String>) {
        self.last_error = Some(message.into());
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(error) = &self.last_error {
            lines.push(format!("error: {error}"));
        }
        lines.push(format!(
            "devices: {} total / {} shown / unknown_sources {}",
            self.rows.len(),
            self.filtered_rows().len(),
            self.unknown_source_count
        ));
        for row in self.filtered_rows() {
            lines.push(format!(
                "device {} | {} | {} | {} | {} | sessions={} | last_seen_at_ms={}",
                row.id,
                row.display_name,
                row.transport
                    .map(|transport| transport.as_str())
                    .unwrap_or("unknown"),
                row.evidence.label(),
                if row.revoked {
                    "revoked history"
                } else {
                    "active"
                },
                row.session_count,
                row.last_seen_at_ms
            ));
        }
        if let Some(detail) = self.detail() {
            lines.push(format!(
                "detail {} | identity={} | notes={} | public_key_present={}",
                detail.device_id, detail.identity_source, detail.notes, detail.public_key_present
            ));
        }
        if let Some(action) = &self.confirmation.pending() {
            lines.push(format!(
                "confirmation pending: {} (confirmed={})",
                action.label(),
                self.confirmation.is_confirmed()
            ));
        }
        lines
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayCounterStatus {
    Live,
    Stale,
    Unknown,
    Unavailable,
}

impl GatewayCounterStatus {
    fn parse(value: &str) -> Self {
        match value {
            "live" => Self::Live,
            "stale" => Self::Stale,
            "unavailable" => Self::Unavailable,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayTrafficModel {
    pub counters: GatewayCountersView,
    pub status: String,
    pub status_label: String,
    pub updated_at_ms: Option<i64>,
    pub age_ms: Option<i64>,
}

impl GatewayTrafficModel {
    fn from_view(view: &proxybot_core::GatewayTrafficView, now_ms: i64) -> Self {
        let status = GatewayCounterStatus::parse(&view.counters_status);
        Self {
            counters: view.counters.clone(),
            status: view.counters_status.clone(),
            status_label: status.label().into(),
            updated_at_ms: view.updated_at_ms,
            age_ms: view
                .updated_at_ms
                .map(|updated| now_ms.saturating_sub(updated).max(0)),
        }
    }

    pub fn counter_text(value: Option<u64>) -> String {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".into())
    }

    pub fn is_live(&self) -> bool {
        self.status == "live"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayFlowEvidenceModel {
    pub freshness: String,
    pub freshness_label: String,
    pub counters: GatewayFlowCountersView,
    pub updated_at_ms: Option<i64>,
    pub age_ms: Option<i64>,
    pub capture_error: Option<String>,
    pub scope: String,
    pub scope_text: String,
    pub application_plaintext: bool,
}

impl GatewayFlowEvidenceModel {
    fn from_view(view: &GatewayFlowEvidenceView, now_ms: i64) -> Self {
        let status = GatewayCounterStatus::parse(&view.freshness);
        Self {
            freshness: view.freshness.clone(),
            freshness_label: status.label().into(),
            counters: view.counters.clone(),
            updated_at_ms: view.updated_at_ms,
            age_ms: view
                .updated_at_ms
                .map(|updated| now_ms.saturating_sub(updated).max(0)),
            capture_error: view.capture_error.clone(),
            scope: view.scope.clone(),
            scope_text: flow_scope_text(&view.scope, view.application_plaintext),
            application_plaintext: view.application_plaintext,
        }
    }
}

fn flow_scope_text(scope: &str, application_plaintext: bool) -> String {
    if application_plaintext {
        return "application plaintext reported by source".into();
    }
    if scope == "l3_l4_metadata_only" {
        return "L3/L4 metadata only (not application plaintext; no payload; forwarding/decryption unproven)"
            .into();
    }
    "unknown evidence scope (no application plaintext claim)".into()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayPeerModel {
    pub transport: String,
    pub identity: String,
    pub display_name: Option<String>,
    pub tunnel_addr: Option<String>,
    pub source_ip: Option<String>,
    pub last_handshake_at_ms: Option<i64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub online: bool,
    pub last_error: Option<String>,
    pub has_transport_peer_id: bool,
}

impl From<&GatewayPeerView> for GatewayPeerModel {
    fn from(peer: &GatewayPeerView) -> Self {
        Self {
            transport: peer.transport.clone(),
            identity: peer.identity.clone(),
            display_name: peer.display_name.clone(),
            tunnel_addr: peer.tunnel_addr.clone(),
            source_ip: peer.source_ip.clone(),
            last_handshake_at_ms: peer.last_handshake_at_ms,
            rx_bytes: peer.rx_bytes,
            tx_bytes: peer.tx_bytes,
            online: peer.online,
            last_error: peer.last_error.clone(),
            has_transport_peer_id: peer.transport_peer_id.is_some(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayModel {
    pub supported: bool,
    pub available: bool,
    pub source: String,
    pub transport: Option<TransportId>,
    pub transport_label: String,
    pub maturity: Option<TransportMaturity>,
    pub health: GatewayHealth,
    pub health_label: String,
    pub listen_endpoint: Option<String>,
    pub requested_block_quic: bool,
    pub traffic: Option<GatewayTrafficModel>,
    pub flow_evidence: GatewayFlowEvidenceModel,
    pub peers: Vec<GatewayPeerModel>,
    pub lifecycle: Option<GatewayLifecycleView>,
    pub recovery: GatewayRecoveryView,
    pub timeline: Vec<GatewayTimelineEntry>,
    pub state_updated_at_ms: Option<i64>,
    pub error: Option<String>,
    pub peer_online_window_ms: i64,
}

impl GatewayModel {
    pub fn from_status(status: &GatewayUiStatus, now_ms: i64) -> Self {
        let transport = match status.transport.as_deref() {
            Some("wireguard") => Some(TransportId::WireGuard),
            Some("singbox") => Some(TransportId::SingBox),
            _ => None,
        };
        let health = GatewayHealth::from_persisted_state(&status.health);
        let (transport_label, maturity) = match transport {
            Some(transport) => (
                transport.display_label().to_string(),
                Some(transport.maturity()),
            ),
            None => {
                if status.supported {
                    ("Gateway (no active transport)".into(), None)
                } else {
                    ("Gateway unsupported on this platform".into(), None)
                }
            }
        };
        Self {
            supported: status.supported,
            available: status.available,
            source: status.source.clone(),
            transport,
            transport_label,
            maturity,
            health,
            health_label: health.as_str().into(),
            listen_endpoint: status.listen_endpoint.clone(),
            requested_block_quic: status.requested_policy.block_quic,
            traffic: status
                .traffic
                .as_ref()
                .map(|traffic| GatewayTrafficModel::from_view(traffic, now_ms)),
            flow_evidence: GatewayFlowEvidenceModel::from_view(&status.flow_evidence, now_ms),
            peers: status.peers.iter().map(GatewayPeerModel::from).collect(),
            lifecycle: status.lifecycle.clone(),
            recovery: status.recovery.clone(),
            timeline: status.timeline.clone(),
            state_updated_at_ms: status.state_updated_at_ms,
            error: status.error.clone(),
            peer_online_window_ms: status.peer_online_window_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GatewayPage {
    model: GatewayModel,
    confirmation: D5Confirmation,
    last_error: Option<String>,
    last_control_outcome: Option<String>,
    doctor_singbox: Option<GatewayDoctorReport>,
    doctor_wireguard: Option<GatewayDoctorReport>,
    doctor_singbox_error: Option<String>,
    doctor_wireguard_error: Option<String>,
}

impl GatewayPage {
    pub fn from_status(status: &GatewayUiStatus, now_ms: i64) -> Self {
        Self {
            model: GatewayModel::from_status(status, now_ms),
            confirmation: D5Confirmation::default(),
            last_error: None,
            last_control_outcome: None,
            doctor_singbox: None,
            doctor_wireguard: None,
            doctor_singbox_error: None,
            doctor_wireguard_error: None,
        }
    }

    pub fn model(&self) -> &GatewayModel {
        &self.model
    }

    pub fn apply_status(&mut self, status: &GatewayUiStatus, now_ms: i64) {
        self.model = GatewayModel::from_status(status, now_ms);
        self.last_error = None;
    }

    /// Apply one typed read-only engine doctor report; clears only that
    /// transport's previous doctor error.
    pub fn apply_doctor(&mut self, transport: TransportId, report: &GatewayDoctorReport) {
        match transport {
            TransportId::SingBox => {
                self.doctor_singbox = Some(report.clone());
                self.doctor_singbox_error = None;
            }
            TransportId::WireGuard => {
                self.doctor_wireguard = Some(report.clone());
                self.doctor_wireguard_error = None;
            }
        }
    }

    /// Honest doctor query failure: drop the stale report for that transport so
    /// the UI never shows an old ready state after a failed query.
    pub fn apply_doctor_error(&mut self, transport: TransportId, message: impl Into<String>) {
        let message = message.into();
        match transport {
            TransportId::SingBox => {
                self.doctor_singbox = None;
                self.doctor_singbox_error = Some(message);
            }
            TransportId::WireGuard => {
                self.doctor_wireguard = None;
                self.doctor_wireguard_error = Some(message);
            }
        }
    }

    pub fn doctor(&self, transport: TransportId) -> Option<&GatewayDoctorReport> {
        match transport {
            TransportId::SingBox => self.doctor_singbox.as_ref(),
            TransportId::WireGuard => self.doctor_wireguard.as_ref(),
        }
    }

    pub fn doctor_error(&self, transport: TransportId) -> Option<&str> {
        match transport {
            TransportId::SingBox => self.doctor_singbox_error.as_deref(),
            TransportId::WireGuard => self.doctor_wireguard_error.as_deref(),
        }
    }

    pub fn doctor_availability(&self, transport: TransportId) -> String {
        availability_text(self.doctor(transport), self.doctor_error(transport))
    }

    pub fn doctor_overall(&self, transport: TransportId) -> String {
        overall_text(self.doctor(transport), self.doctor_error(transport))
    }

    pub fn apply_control_outcome(&mut self, outcome: &proxybot_core::GatewayControlOutcome) {
        // This records only a typed outcome; health/counters/recovery are
        // updated solely by a fresh GatewayStatus query.
        self.last_control_outcome = Some(match outcome {
            proxybot_core::GatewayControlOutcome::Started {
                instance_id,
                delegated_to_launchd,
                ..
            } => format!(
                "started: instance={} launchd={}",
                instance_id.as_deref().unwrap_or("unknown"),
                delegated_to_launchd
            ),
            proxybot_core::GatewayControlOutcome::Stopped {
                already_stopped,
                stale_recovery,
                ..
            } => format!(
                "stopped: already_stopped={} stale_recovery={}",
                already_stopped, stale_recovery
            ),
        });
    }

    pub fn apply_error(&mut self, message: impl Into<String>) {
        self.last_error = Some(message.into());
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn last_control_outcome(&self) -> Option<&str> {
        self.last_control_outcome.as_deref()
    }

    pub fn pending_confirmation(&self) -> Option<&D5DangerousAction> {
        self.confirmation.pending()
    }

    pub fn request_confirmation(&mut self, action: D5DangerousAction) {
        self.confirmation.request(action);
    }

    pub fn confirm_confirmation(&mut self) -> bool {
        self.confirmation.confirm()
    }

    pub fn cancel_confirmation(&mut self) -> bool {
        self.confirmation.cancel()
    }

    pub fn start_request(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayControlRequest, D5ModelError> {
        let action = D5DangerousAction::GatewayStart { transport };
        if self.confirmation.take(&action) {
            Ok(GatewayControlRequest::start(transport).confirm())
        } else {
            Err(D5ModelError::ConfirmationRequired {
                action: action.label(),
            })
        }
    }

    pub fn stop_request(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayControlRequest, D5ModelError> {
        let action = D5DangerousAction::GatewayStop { transport };
        if self.confirmation.take(&action) {
            Ok(GatewayControlRequest::stop(transport).confirm())
        } else {
            Err(D5ModelError::ConfirmationRequired {
                action: action.label(),
            })
        }
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(error) = &self.last_error {
            lines.push(format!("error: {error}"));
        }
        lines.push(format!(
            "gateway: supported={} available={} source={} transport={} health={}",
            self.model.supported,
            self.model.available,
            self.model.source,
            self.model.transport_label,
            self.model.health_label
        ));
        lines.push(format!(
            "endpoint: {} | block_quic={} | online_window_ms={}",
            self.model.listen_endpoint.as_deref().unwrap_or("unknown"),
            self.model.requested_block_quic,
            self.model.peer_online_window_ms
        ));
        if let Some(traffic) = &self.model.traffic {
            lines.push(format!(
                "counters: status={} age_ms={} http={} https={} dns_queries={} udp_blocked={} quic_blocked={} ipv6_dropped={} rejected={}",
                traffic.status_label,
                traffic
                    .age_ms
                    .map(|age| age.to_string())
                    .unwrap_or_else(|| "unknown".into()),
                GatewayTrafficModel::counter_text(traffic.counters.http_captured),
                GatewayTrafficModel::counter_text(traffic.counters.https_captured),
                GatewayTrafficModel::counter_text(traffic.counters.dns_queries),
                GatewayTrafficModel::counter_text(traffic.counters.udp_blocked),
                GatewayTrafficModel::counter_text(traffic.counters.quic_blocked),
                GatewayTrafficModel::counter_text(traffic.counters.ipv6_dropped),
                GatewayTrafficModel::counter_text(traffic.counters.rejected_packets)
            ));
        } else {
            lines.push("counters: unavailable (no traffic view)".into());
        }
        let flow = &self.model.flow_evidence;
        lines.push(format!(
            "flow: freshness={} age_ms={} l3_packets={} l3_bytes={} l4_flows={} l4_packets={} l4_bytes={} application_plaintext={} scope={} error={}",
            flow.freshness_label,
            flow.age_ms
                .map(|age| age.to_string())
                .unwrap_or_else(|| "unknown".into()),
            GatewayTrafficModel::counter_text(flow.counters.l3_packets),
            GatewayTrafficModel::counter_text(flow.counters.l3_bytes),
            GatewayTrafficModel::counter_text(flow.counters.l4_flows),
            GatewayTrafficModel::counter_text(flow.counters.l4_packets),
            GatewayTrafficModel::counter_text(flow.counters.l4_bytes),
            flow.application_plaintext,
            flow.scope_text,
            flow.capture_error.as_deref().unwrap_or("none"),
        ));
        lines.push(format!(
            "recovery: status={} errors={} timeline_events={}",
            self.model.recovery.status,
            self.model.recovery.errors.len(),
            self.model.timeline.len()
        ));
        for error in &self.model.recovery.errors {
            lines.push(format!("recovery error: {error}"));
        }
        if let Some(error) = &self.model.error {
            lines.push(format!("gateway error: {error}"));
        }
        for entry in &self.model.timeline {
            lines.push(format!(
                "timeline {} at_ms={} {}",
                entry.kind, entry.at_ms, entry.detail
            ));
        }
        for peer in &self.model.peers {
            lines.push(format!(
                "peer {} | identity={} | online={} | handshake_at_ms={} | rx={} | tx={} | error={}",
                peer.display_name.as_deref().unwrap_or("unnamed"),
                peer.identity,
                peer.online,
                peer.last_handshake_at_ms
                    .map(|at| at.to_string())
                    .unwrap_or_else(|| "never".into()),
                peer.rx_bytes,
                peer.tx_bytes,
                peer.last_error.as_deref().unwrap_or("none")
            ));
        }
        if let Some(action) = &self.confirmation.pending() {
            lines.push(format!(
                "confirmation pending: {} (confirmed={})",
                action.label(),
                self.confirmation.is_confirmed()
            ));
        }
        if let Some(outcome) = &self.last_control_outcome {
            lines.push(format!("last control outcome: {outcome}"));
        }
        for (label, transport) in [
            ("singbox", TransportId::SingBox),
            ("wireguard", TransportId::WireGuard),
        ] {
            if let Some(report) = self.doctor(transport) {
                for line in report.render_lines() {
                    lines.push(format!("{label} {line}"));
                }
            } else if let Some(error) = self.doctor_error(transport) {
                lines.push(format!("{label} doctor error: {error}"));
            } else {
                lines.push(format!("{label} doctor: UNKNOWN (not fetched)"));
            }
        }
        lines
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupModel {
    pub platform: String,
    pub data_dir: String,
    pub passthrough_path: String,
    pub gateway_supported: bool,
    pub lan_ip: String,
    pub quic_policy: String,
    pub proxy_port: u16,
    pub transparent_port: u16,
    pub web_port: u16,
    pub ca_port: u16,
    pub ca_url: String,
    pub ca_page_url: String,
    pub gateway_active: bool,
}

impl From<&SetupInfo> for SetupModel {
    fn from(setup: &SetupInfo) -> Self {
        Self {
            platform: setup.platform.clone(),
            data_dir: setup.data_dir.clone(),
            passthrough_path: setup.passthrough_path.clone(),
            gateway_supported: setup.gateway_supported,
            lan_ip: setup.lan_ip.clone(),
            quic_policy: setup.quic_policy.clone(),
            proxy_port: setup.proxy_port,
            transparent_port: setup.transparent_port,
            web_port: setup.web_port,
            ca_port: setup.ca_port,
            ca_url: setup.ca_url.clone(),
            ca_page_url: setup.ca_page_url.clone(),
            gateway_active: setup.gateway_active,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupPeerRow {
    pub id: String,
    pub name: String,
    pub status: PeerStatus,
    pub tunnel_ip: String,
    pub public_key: Option<String>,
    pub generation: u32,
    pub issued_endpoint: String,
}

impl From<&PeerSummary> for SetupPeerRow {
    fn from(peer: &PeerSummary) -> Self {
        Self {
            id: peer.id.clone(),
            name: peer.name.clone(),
            status: peer.status,
            tunnel_ip: peer.tunnel_ip.to_string(),
            public_key: peer.public_key.clone(),
            generation: peer.generation,
            issued_endpoint: peer.issued_endpoint.clone(),
        }
    }
}

struct OneTimePeerReveal {
    delivery: PeerDelivery,
    config_visible: bool,
    qr_visible: bool,
}

impl fmt::Debug for OneTimePeerReveal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OneTimePeerReveal")
            .field("peer", self.delivery.peer())
            .field("config_visible", &self.config_visible)
            .field("qr_visible", &self.qr_visible)
            .field("config_text", &"<redacted>")
            .field("qr_svg", &"<redacted>")
            .finish()
    }
}

pub struct SetupPage {
    model: SetupModel,
    peers: Vec<SetupPeerRow>,
    ca_certificate: Option<CaCertificate>,
    ca_visible: bool,
    peer_reveal: Option<OneTimePeerReveal>,
    confirmation: D5Confirmation,
    last_error: Option<String>,
}

impl fmt::Debug for SetupPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupPage")
            .field("model", &self.model)
            .field("peers", &self.peers)
            .field("ca_visible", &self.ca_visible)
            .field(
                "peer_reveal",
                &self
                    .peer_reveal
                    .as_ref()
                    .map(|_| "<one-time peer secret hidden>"),
            )
            .field("confirmation", &self.confirmation)
            .field("last_error", &self.last_error)
            .finish()
    }
}

impl SetupPage {
    pub fn from_setup(setup: &SetupInfo) -> Self {
        Self {
            model: SetupModel::from(setup),
            peers: Vec::new(),
            ca_certificate: None,
            ca_visible: false,
            peer_reveal: None,
            confirmation: D5Confirmation::default(),
            last_error: None,
        }
    }

    pub fn model(&self) -> &SetupModel {
        &self.model
    }

    pub fn apply_setup(&mut self, setup: &SetupInfo) {
        self.model = SetupModel::from(setup);
    }

    pub fn peers(&self) -> &[SetupPeerRow] {
        &self.peers
    }

    pub fn apply_peers(&mut self, peers: &[PeerSummary]) {
        self.peers = peers.iter().map(SetupPeerRow::from).collect();
    }

    pub fn attach_ca_certificate(&mut self, certificate: CaCertificate) {
        self.ca_certificate = Some(certificate);
        self.ca_visible = false;
    }

    /// Refresh CA data while preserving explicit visibility only when the same
    /// certificate is still current; a changed/removed cert is hidden again.
    pub fn apply_ca_certificate(&mut self, certificate: Option<CaCertificate>) {
        match certificate {
            Some(certificate) => {
                if self
                    .ca_certificate
                    .as_ref()
                    .is_none_or(|current| current.pem != certificate.pem)
                {
                    self.ca_visible = false;
                }
                self.ca_certificate = Some(certificate);
            }
            None => {
                self.ca_certificate = None;
                self.ca_visible = false;
            }
        }
    }

    pub fn show_ca_certificate(&mut self) -> Option<&str> {
        let certificate = self.ca_certificate.as_ref()?;
        self.ca_visible = true;
        Some(&certificate.pem)
    }

    /// Copy is only available after the explicit show step.
    pub fn copy_ca_certificate(&self) -> Option<&str> {
        if !self.ca_visible {
            return None;
        }
        self.ca_certificate
            .as_ref()
            .map(|certificate| certificate.pem.as_str())
    }

    pub fn clear_ca_certificate(&mut self) -> bool {
        self.ca_visible = false;
        self.ca_certificate.take().is_some()
    }

    /// Store at most one one-time delivery; a new reveal replaces/drops the old
    /// delivery (zeroizing its secrets). Nothing is serialized or logged.
    pub fn reveal_peer_delivery(&mut self, delivery: PeerDelivery) {
        self.peer_reveal = Some(OneTimePeerReveal {
            delivery,
            config_visible: false,
            qr_visible: false,
        });
    }

    pub fn show_peer_config(&mut self) -> Option<&str> {
        let reveal = self.peer_reveal.as_mut()?;
        reveal.config_visible = true;
        Some(reveal.delivery.config_text())
    }

    pub fn copy_peer_config(&self) -> Option<&str> {
        let reveal = self.peer_reveal.as_ref()?;
        reveal.config_visible.then(|| reveal.delivery.config_text())
    }

    pub fn show_peer_qr(&mut self) -> Option<&str> {
        let reveal = self.peer_reveal.as_mut()?;
        reveal.qr_visible = true;
        Some(reveal.delivery.qr_svg())
    }

    pub fn copy_peer_qr(&self) -> Option<&str> {
        let reveal = self.peer_reveal.as_ref()?;
        reveal.qr_visible.then(|| reveal.delivery.qr_svg())
    }

    pub fn peer_secret_revealed(&self) -> bool {
        self.peer_reveal.is_some()
    }

    /// Drop the one-time delivery and zeroize its private key/config/QR.
    pub fn clear_peer_delivery(&mut self) -> bool {
        self.peer_reveal.take().is_some()
    }

    pub fn pending_confirmation(&self) -> Option<&D5DangerousAction> {
        self.confirmation.pending()
    }

    pub fn request_confirmation(&mut self, action: D5DangerousAction) {
        self.confirmation.request(action);
    }

    pub fn confirm_confirmation(&mut self) -> bool {
        self.confirmation.confirm()
    }

    pub fn cancel_confirmation(&mut self) -> bool {
        self.confirmation.cancel()
    }

    fn take_peer_command(
        &mut self,
        action: D5DangerousAction,
        command: PeerAdminCommand,
    ) -> Result<PeerAdminCommand, D5ModelError> {
        if self.confirmation.take(&action) {
            Ok(command)
        } else {
            Err(D5ModelError::ConfirmationRequired {
                action: action.label(),
            })
        }
    }

    pub fn add_peer_command(&mut self, name: &str) -> Result<PeerAdminCommand, D5ModelError> {
        self.take_peer_command(
            D5DangerousAction::AddPeer { name: name.into() },
            PeerAdminCommand::Add { name: name.into() },
        )
    }

    pub fn revoke_peer_command(&mut self, peer_id: &str) -> Result<PeerAdminCommand, D5ModelError> {
        self.take_peer_command(
            D5DangerousAction::RevokePeer {
                peer_id: peer_id.into(),
            },
            PeerAdminCommand::Revoke { id: peer_id.into() },
        )
    }

    pub fn reissue_peer_command(
        &mut self,
        peer_id: &str,
    ) -> Result<PeerAdminCommand, D5ModelError> {
        self.take_peer_command(
            D5DangerousAction::ReissuePeer {
                peer_id: peer_id.into(),
            },
            PeerAdminCommand::Reissue { id: peer_id.into() },
        )
    }

    pub fn rotate_peer_key_command(
        &mut self,
        peer_id: &str,
    ) -> Result<PeerAdminCommand, D5ModelError> {
        self.take_peer_command(
            D5DangerousAction::RotatePeerKey {
                peer_id: peer_id.into(),
            },
            PeerAdminCommand::RotateKey { id: peer_id.into() },
        )
    }

    pub fn rotate_server_command(&mut self) -> Result<PeerAdminCommand, D5ModelError> {
        self.take_peer_command(
            D5DangerousAction::RotateServer,
            PeerAdminCommand::RotateServer,
        )
    }

    pub fn apply_error(&mut self, message: impl Into<String>) {
        self.last_error = Some(message.into());
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(error) = &self.last_error {
            lines.push(format!("error: {error}"));
        }
        lines.push(format!(
            "setup platform={} lan_ip={} data_dir={} passthrough={}",
            self.model.platform,
            self.model.lan_ip,
            self.model.data_dir,
            self.model.passthrough_path
        ));
        lines.push(format!(
            "proxy http={}:{} https_capture_port={} web_port={} block_quic={}",
            self.model.lan_ip,
            self.model.proxy_port,
            self.model.transparent_port,
            self.model.web_port,
            self.model.quic_policy == "block"
        ));
        lines.push(format!(
            "ca url={} page={} certificate_visible={}",
            self.model.ca_url, self.model.ca_page_url, self.ca_visible
        ));
        lines.push(format!(
            "gateway supported={} active={}",
            self.model.gateway_supported, self.model.gateway_active
        ));
        for peer in &self.peers {
            lines.push(format!(
                "peer {} | {} | {:?} | tunnel={} | endpoint={} | generation={}",
                peer.id,
                peer.name,
                peer.status,
                peer.tunnel_ip,
                peer.issued_endpoint,
                peer.generation
            ));
        }
        if self.peer_reveal.is_some() {
            lines.push(
                "peer secret: revealed for one-time use; config/QR only via explicit show/copy/clear"
                    .into(),
            );
        } else {
            lines.push("peer secret: not revealed".into());
        }
        if let Some(action) = &self.confirmation.pending() {
            lines.push(format!(
                "confirmation pending: {} (confirmed={})",
                action.label(),
                self.confirmation.is_confirmed()
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doctor::{GatewayDoctorStatus, test_report};
    use proxybot_core::{
        GatewayControlOutcome, GatewayPathPolicyView, GatewayTrafficPolicyView, GatewayTrafficView,
        SourceGroups, SourceSummary,
    };
    use proxybot_engine::gateway::wireguard_peer::{WireGuardPeerManager, WireGuardServerConfig};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn record(
        id: &str,
        name: &str,
        transport: DeviceTransport,
        identity_source: &str,
        confidence: &str,
        status: DeviceStatus,
    ) -> DeviceRecord {
        DeviceRecord {
            device_id: id.into(),
            transport,
            identity_source: identity_source.into(),
            confidence: confidence.into(),
            public_key: (transport == DeviceTransport::WireGuard)
                .then_some("public-key-fixture".into()),
            tunnel_addr: (transport == DeviceTransport::WireGuard)
                .then_some("10.7.0.2".parse().unwrap()),
            source_ip: (transport == DeviceTransport::SingBox)
                .then_some("192.168.50.23".parse().unwrap()),
            display_name: name.into(),
            notes: format!("notes for {name}"),
            status,
            network: Some("en0/home".into()),
            generation: Some(1),
            instance_id: Some("gw-fixture".into()),
            first_seen_at_ms: 1_000,
            last_seen_at_ms: 2_000,
            last_session_at_ms: Some(2_000),
            session_count: 3,
            revoked_at_ms: (status == DeviceStatus::Revoked).then_some(3_000),
            created_at_ms: 1_000,
            updated_at_ms: 3_000,
        }
    }

    fn fixture_records() -> Vec<DeviceRecord> {
        vec![
            record(
                "dev-confirmed",
                "Phone",
                DeviceTransport::WireGuard,
                "wireguard_peer",
                "confirmed",
                DeviceStatus::Active,
            ),
            record(
                "dev-inferred",
                "LAN laptop",
                DeviceTransport::SingBox,
                "tun_source_ip",
                "inferred",
                DeviceStatus::Active,
            ),
            record(
                "dev-revoked",
                "Old phone",
                DeviceTransport::WireGuard,
                "wireguard_peer",
                "confirmed",
                DeviceStatus::Revoked,
            ),
        ]
    }

    fn fixture_sources() -> SourceGroups {
        SourceGroups {
            sources: vec![SourceSummary {
                client_ip: Some("192.168.50.99".into()),
                source_type: "gateway".into(),
                identity_source: "unknown".into(),
                confidence: "unknown".into(),
                device_id: None,
                count: 2,
                last_ts: 4_000,
            }],
            unknown_count: 2,
        }
    }

    fn running_status() -> GatewayUiStatus {
        let mut status =
            proxybot_core::empty_gateway_status(true, "wireguard_daemon", "running", None);
        status.available = true;
        status.transport = Some("wireguard".into());
        status.listen_endpoint = Some("192.0.2.10:51820".into());
        status.traffic = Some(GatewayTrafficView {
            policy: GatewayTrafficPolicyView {
                http: GatewayPathPolicyView {
                    handling: "capture".into(),
                    inspection: "metadata".into(),
                },
                ..GatewayTrafficPolicyView::default()
            },
            counters: GatewayCountersView {
                http_captured: Some(2),
                https_captured: Some(1),
                dns_queries: Some(4),
                udp_blocked: Some(1),
                quic_blocked: Some(1),
                ipv6_dropped: None,
                rejected_packets: Some(0),
                ..GatewayCountersView::default()
            },
            counters_status: "live".into(),
            updated_at_ms: Some(9_000),
        });
        status.flow_evidence = GatewayFlowEvidenceView {
            freshness: "live".into(),
            counters: GatewayFlowCountersView {
                l3_packets: Some(5),
                l3_bytes: Some(900),
                l4_flows: Some(2),
                l4_packets: Some(4),
                l4_bytes: Some(800),
                per_class: Default::default(),
            },
            updated_at_ms: Some(9_500),
            capture_error: None,
            scope: "l3_l4_metadata_only".into(),
            application_plaintext: false,
        };
        status.peers = vec![GatewayPeerView {
            transport: "wireguard".into(),
            identity: "transport_confirmed".into(),
            transport_peer_id: Some("fixture-public-key".into()),
            tunnel_addr: Some("10.7.0.2".into()),
            source_ip: None,
            display_name: Some("Phone".into()),
            last_handshake_at_ms: Some(9_500),
            rx_bytes: 123,
            tx_bytes: 456,
            last_error: None,
            online: true,
        }];
        status.lifecycle = Some(GatewayLifecycleView {
            instance_id: "gw-fixture".into(),
            supervisor_pid: 111,
            child_pid: Some(112),
            started_at_ms: 9_000,
            last_heartbeat_at_ms: 9_900,
        });
        status.recovery = GatewayRecoveryView {
            status: "success".into(),
            errors: Vec::new(),
        };
        status.timeline = vec![GatewayTimelineEntry {
            at_ms: 9_500,
            kind: "peer_handshake".into(),
            detail: "WireGuard handshake: Phone".into(),
        }];
        status.state_updated_at_ms = Some(9_900);
        status
    }

    fn setup_info() -> SetupInfo {
        SetupInfo {
            platform: "macos".into(),
            data_dir: "/tmp/proxybot-d5-test".into(),
            passthrough_path: "/tmp/proxybot-d5-test/rules/passthrough.txt".into(),
            gateway_supported: true,
            lan_ip: "192.0.2.10".into(),
            quic_policy: "direct".into(),
            proxy_port: 18088,
            transparent_port: 18089,
            web_port: 18899,
            ca_port: 18090,
            ca_url: "http://192.0.2.10:18090/ca.crt".into(),
            ca_page_url: "http://192.0.2.10:18090/".into(),
            gateway_active: false,
        }
    }

    #[test]
    fn devices_cover_evidence_filters_detail_and_confirmed_actions() {
        let records = fixture_records();
        let sources = fixture_sources();
        let mut page = DevicesPage::from_engine(&records, &sources);
        assert_eq!(page.rows().len(), 4);
        assert_eq!(page.unknown_source_count(), 2);
        page.set_filter(DeviceFilter::Confirmed);
        assert!(
            page.filtered_rows()
                .iter()
                .all(|row| row.evidence == DeviceEvidence::Confirmed)
        );
        page.set_filter(DeviceFilter::Inferred);
        assert_eq!(page.filtered_rows().len(), 1);
        page.set_filter(DeviceFilter::Unknown);
        assert_eq!(page.filtered_rows().len(), 1);
        assert!(!page.filtered_rows()[0].registered);
        page.set_filter(DeviceFilter::Revoked);
        assert_eq!(page.filtered_rows().len(), 1);
        assert!(page.filtered_rows()[0].revoked);

        page.set_filter(DeviceFilter::All);
        assert!(page.select("dev-confirmed"));
        assert_eq!(page.detail().unwrap().notes, "notes for Phone");
        let rename = page
            .prepare_rename("dev-confirmed", "  New phone  ", Some("new note"))
            .unwrap();
        assert_eq!(
            rename.to_core_command(),
            proxybot_core::Command::RenameDevice {
                device_id: "dev-confirmed".into(),
                display_name: "New phone".into(),
                notes: Some("new note".into()),
            }
        );
        assert!(matches!(
            page.prepare_rename("dev-confirmed", "   ", None),
            Err(D5ModelError::InvalidDisplayName { .. })
        ));
        assert!(matches!(
            page.prepare_rename("source:0:gateway", "Unknown", None),
            Err(D5ModelError::DeviceNotFound { .. })
        ));
        assert!(matches!(
            page.revoke_device("dev-confirmed"),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
        page.request_confirmation(D5DangerousAction::RevokeDevice {
            device_id: "dev-confirmed".into(),
        });
        assert!(page.confirm_confirmation());
        let revoke = page.revoke_device("dev-confirmed").unwrap();
        assert_eq!(
            revoke.to_core_command(),
            proxybot_core::Command::RevokeDevice {
                device_id: "dev-confirmed".into()
            }
        );
        let mut revoked = records[0].clone();
        revoked.status = DeviceStatus::Revoked;
        revoked.revoked_at_ms = Some(5_000);
        page.apply_updated(&revoked);
        assert!(page.detail().unwrap().revoked_at_ms == Some(5_000));
        assert!(page.select("dev-confirmed"));
        assert_eq!(page.detail().unwrap().status, DeviceStatus::Revoked);
        assert!(
            page.rows()
                .iter()
                .any(|row| row.id == "dev-confirmed" && row.revoked)
        );

        page.request_confirmation(D5DangerousAction::DeleteDevice {
            device_id: "dev-confirmed".into(),
        });
        assert!(page.confirm_confirmation());
        let delete = page.delete_device("dev-confirmed").unwrap();
        assert_eq!(
            delete.to_core_command(),
            proxybot_core::Command::DeleteDevice {
                device_id: "dev-confirmed".into()
            }
        );
        assert!(page.apply_deleted("dev-confirmed"));
        assert!(page.detail().is_none());
        assert!(!page.rows().iter().any(|row| row.id == "dev-confirmed"));

        let before = page.rows().to_vec();
        page.apply_error("engine rejected rename");
        assert_eq!(page.last_error(), Some("engine rejected rename"));
        assert_eq!(page.rows(), before.as_slice());
        page.request_confirmation(D5DangerousAction::DeleteDevice {
            device_id: "dev-confirmed".into(),
        });
        assert!(page.cancel_confirmation());
        assert!(page.pending_confirmation().is_none());
        assert!(matches!(
            page.delete_device("dev-confirmed"),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
    }

    #[test]
    fn gateway_models_truthful_counters_and_confirmed_start_stop() {
        let status = running_status();
        let mut page = GatewayPage::from_status(&status, 10_000);
        let model = page.model();
        assert_eq!(model.transport, Some(TransportId::WireGuard));
        assert_eq!(
            model.transport_label,
            "WireGuard (Release Candidate, opt-in)"
        );
        assert_eq!(
            model.maturity,
            Some(TransportMaturity::ReleaseCandidateOptIn)
        );
        assert_eq!(model.health, GatewayHealth::Running);
        let traffic = model.traffic.as_ref().unwrap();
        assert!(traffic.is_live());
        assert_eq!(traffic.age_ms, Some(1_000));
        assert_eq!(
            GatewayTrafficModel::counter_text(traffic.counters.ipv6_dropped),
            "unknown"
        );
        assert_eq!(
            GatewayTrafficModel::counter_text(traffic.counters.http_captured),
            "2"
        );
        let flow = &model.flow_evidence;
        assert_eq!(flow.freshness, "live");
        assert_eq!(flow.freshness_label, "live");
        assert_eq!(flow.counters.l3_packets, Some(5));
        assert_eq!(flow.counters.l3_bytes, Some(900));
        assert_eq!(flow.counters.l4_flows, Some(2));
        assert_eq!(flow.counters.l4_packets, Some(4));
        assert_eq!(flow.counters.l4_bytes, Some(800));
        assert_eq!(flow.age_ms, Some(500));
        assert!(!flow.application_plaintext);
        assert!(flow.scope_text.contains("L3/L4 metadata only"));
        assert!(flow.scope_text.contains("not application plaintext"));
        let lines = page.render_lines().join("\n");
        assert!(lines.contains("counters: status=live"));
        assert!(lines.contains("flow: freshness=live"));
        assert!(lines.contains("l3_packets=5"));
        assert!(lines.contains("l4_flows=2"));
        assert!(lines.contains("application_plaintext=false"));
        assert!(lines.contains("not application plaintext"));
        assert!(lines.contains("timeline peer_handshake"));
        assert!(lines.contains("recovery: status=success"));
        assert!(lines.contains("WireGuard (Release Candidate, opt-in)"));

        // Legacy/missing flow evidence defaults to unknown, never zero.
        let mut no_flow = status.clone();
        no_flow.flow_evidence = GatewayFlowEvidenceView::default();
        let no_flow_page = GatewayPage::from_status(&no_flow, 10_000);
        assert_eq!(
            no_flow_page.model().flow_evidence.freshness_label,
            "unknown"
        );
        let no_flow_lines = no_flow_page.render_lines().join("\n");
        assert!(no_flow_lines.contains("flow: freshness=unknown"));
        assert!(no_flow_lines.contains("l3_packets=unknown"));
        assert!(no_flow_lines.contains("l4_flows=unknown"));
        assert!(no_flow_lines.contains("scope=unknown evidence scope"));

        let mut stale = status.clone();
        stale.health = "stale".into();
        stale.traffic.as_mut().unwrap().counters_status = "stale".into();
        let stale_page = GatewayPage::from_status(&stale, 10_000);
        assert_eq!(stale_page.model().health, GatewayHealth::Stale);
        assert!(!stale_page.model().traffic.as_ref().unwrap().is_live());
        assert!(
            stale_page
                .render_lines()
                .join("\n")
                .contains("status=stale")
        );

        let mut recovery = status.clone();
        recovery.health = "recovery_failed".into();
        recovery.recovery = GatewayRecoveryView {
            status: "failed".into(),
            errors: vec!["network restore failed".into()],
        };
        recovery.error = Some("gateway recovery failed".into());
        let recovery_page = GatewayPage::from_status(&recovery, 10_000);
        assert_eq!(recovery_page.model().health, GatewayHealth::RecoveryFailed);
        assert!(
            recovery_page
                .render_lines()
                .join("\n")
                .contains("network restore failed")
        );

        assert!(matches!(
            page.start_request(TransportId::WireGuard),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
        page.request_confirmation(D5DangerousAction::GatewayStart {
            transport: TransportId::WireGuard,
        });
        assert!(page.confirm_confirmation());
        let start = page.start_request(TransportId::WireGuard).unwrap();
        assert!(start.confirmed);
        assert_eq!(start.transport, TransportId::WireGuard);
        page.apply_control_outcome(&GatewayControlOutcome::Started {
            transport: TransportId::WireGuard,
            instance_id: Some("wg-d5".into()),
            supervisor_pid: None,
            delegated_to_launchd: false,
            warnings: vec!["fixture".into()],
        });
        assert_eq!(
            page.model().health,
            GatewayHealth::Running,
            "control outcome must not fabricate/update status health"
        );
        page.apply_error("provider rejected start");
        assert!(page.last_error().is_some());
        page.apply_status(
            &proxybot_core::empty_gateway_status(true, "none", "stopped", None),
            10_000,
        );
        assert_eq!(page.model().health, GatewayHealth::Stopped);
        assert!(page.last_error().is_none());
        assert!(matches!(
            page.stop_request(TransportId::SingBox),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
        page.request_confirmation(D5DangerousAction::GatewayStop {
            transport: TransportId::SingBox,
        });
        assert!(page.confirm_confirmation());
        let stop = page.stop_request(TransportId::SingBox).unwrap();
        assert_eq!(stop.transport, TransportId::SingBox);
        assert!(stop.confirmed);
        assert_eq!(
            page.model().transport_label,
            "Gateway (no active transport)"
        );

        // Doctor state is typed per transport, never claims ready for
        // blocked/warning/unknown, and clears stale reports on failure.
        let mut doctor_page = GatewayPage::from_status(&running_status(), 10_000);
        assert!(doctor_page.doctor(TransportId::SingBox).is_none());
        assert!(
            doctor_page
                .doctor_availability(TransportId::SingBox)
                .contains("UNKNOWN")
        );
        let report = test_report(
            TransportId::SingBox,
            GatewayDoctorStatus::Blocked,
            &[
                ("privileges", GatewayDoctorStatus::Blocked),
                (
                    "singbox_version_compatibility",
                    GatewayDoctorStatus::Unknown,
                ),
            ],
        );
        doctor_page.apply_doctor(TransportId::SingBox, &report);
        assert_eq!(
            doctor_page
                .doctor(TransportId::SingBox)
                .unwrap()
                .overall_label(),
            "BLOCKED"
        );
        let availability = doctor_page.doctor_availability(TransportId::SingBox);
        assert!(availability.contains("未就绪"));
        assert!(availability.contains("HTTP 代理"));
        assert!(!availability.to_ascii_uppercase().contains("READY"));
        assert!(!availability.contains("OK"));
        let rendered = doctor_page.render_lines().join("\n");
        assert!(rendered.contains("singbox doctor overall=BLOCKED"));
        assert!(rendered.contains("[BLOCKED] title privileges"));
        assert!(rendered.contains("[UNKNOWN] title singbox_version_compatibility"));
        doctor_page.apply_doctor_error(TransportId::SingBox, "backend doctor failed");
        assert!(doctor_page.doctor(TransportId::SingBox).is_none());
        assert_eq!(
            doctor_page.doctor_error(TransportId::SingBox),
            Some("backend doctor failed")
        );
        let failed = doctor_page.doctor_availability(TransportId::SingBox);
        assert!(failed.contains("查询失败"));
        assert!(failed.contains("backend doctor failed"));
        assert!(!failed.to_ascii_uppercase().contains("READY"));
        assert!(!failed.contains("OK"));
    }

    #[test]
    fn setup_ca_and_one_time_peer_secret_show_copy_clear_hygiene() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-d5-models-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let state_path = dir.join("wireguard").join("peers.json");
        let mut manager =
            WireGuardPeerManager::open_or_init(&state_path, WireGuardServerConfig::default())
                .unwrap();
        let delivery = manager.add_peer("Phone", Some("192.0.2.10")).unwrap();
        let peer_id = delivery.peer().id.clone();
        let secret_config = delivery.config_text().to_string();
        let secret_qr = delivery.qr_svg().to_string();
        let secret_private = delivery.device_private_key_base64().to_string();

        let mut page = SetupPage::from_setup(&setup_info());
        page.attach_ca_certificate(CaCertificate {
            pem: "-----BEGIN CERTIFICATE-----\nfixture-ca\n-----END CERTIFICATE-----\n".into(),
        });
        assert!(page.copy_ca_certificate().is_none());
        assert!(page.show_ca_certificate().unwrap().contains("fixture-ca"));
        assert!(page.copy_ca_certificate().unwrap().contains("fixture-ca"));
        assert!(!page.render_lines().join("\n").contains("fixture-ca"));
        assert!(page.clear_ca_certificate());
        assert!(page.copy_ca_certificate().is_none());

        assert!(!page.peer_secret_revealed());
        assert!(page.show_peer_config().is_none());
        assert!(page.copy_peer_config().is_none());
        assert!(page.show_peer_qr().is_none());
        page.reveal_peer_delivery(delivery);
        assert!(page.peer_secret_revealed());
        assert!(page.copy_peer_config().is_none());
        assert!(page.show_peer_config().is_some());
        assert_eq!(page.copy_peer_config(), Some(secret_config.as_str()));
        assert!(page.show_peer_qr().is_some());
        assert_eq!(page.copy_peer_qr(), Some(secret_qr.as_str()));
        let debug = format!("{page:?}");
        let render = page.render_lines().join("\n");
        for secret in [&secret_config, &secret_qr, &secret_private] {
            assert!(!debug.contains(secret));
            assert!(!render.contains(secret));
        }
        assert!(debug.contains("<one-time peer secret hidden>"));
        assert!(render.contains("revealed for one-time use"));
        assert!(page.clear_peer_delivery());
        assert!(!page.peer_secret_revealed());
        assert!(page.show_peer_config().is_none());
        assert!(page.copy_peer_qr().is_none());
        assert!(!page.clear_peer_delivery());

        // Second delivery replaces the first (bounded cache of one).
        let delivery2 = manager.add_peer("Laptop", Some("192.0.2.10")).unwrap();
        let secret2 = delivery2.config_text().to_string();
        page.reveal_peer_delivery(delivery2);
        assert!(page.show_peer_config().is_some());
        assert_eq!(page.copy_peer_config(), Some(secret2.as_str()));
        assert!(
            page.render_lines()
                .join("\n")
                .contains("revealed for one-time use")
        );
        assert!(page.clear_peer_delivery());

        assert!(matches!(
            page.add_peer_command("Tablet"),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
        page.request_confirmation(D5DangerousAction::AddPeer {
            name: "Tablet".into(),
        });
        assert!(page.confirm_confirmation());
        let add = page.add_peer_command("Tablet").unwrap();
        assert_eq!(
            add,
            PeerAdminCommand::Add {
                name: "Tablet".into()
            }
        );
        assert!(matches!(
            page.revoke_peer_command(&peer_id),
            Err(D5ModelError::ConfirmationRequired { .. })
        ));
        page.request_confirmation(D5DangerousAction::RevokePeer {
            peer_id: peer_id.clone(),
        });
        assert!(page.confirm_confirmation());
        let revoke = page.revoke_peer_command(&peer_id).unwrap();
        assert_eq!(
            revoke,
            PeerAdminCommand::Revoke {
                id: peer_id.clone()
            }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
