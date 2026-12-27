//! Typed D5 bridge DTOs shared by the backend worker, bridge task and UI.
//! No one-time WireGuard secret (`PeerDelivery`) is placed in any Clone/
//! Debug/Broadcast event here: deliveries travel through the dedicated
//! one-shot backend/EngineBridge channel.

use crate::d5_models::D5DeviceCommand;
use crate::doctor::GatewayDoctorReport;
use crate::redaction::RedactedText;
use proxybot_core::{
    CaCertificate, DeviceRecord, GatewayControlOutcome, GatewayControlRequest, GatewayUiStatus,
    SetupInfo, SourceGroups, TransportId,
};
use proxybot_engine::gateway::wireguard_peer::{EndpointChangeHint, PeerSummary, ServerRotation};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5DeviceRequest {
    List,
    Detail { device_id: String },
    Execute(D5DeviceCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5DeviceCommandOutcome {
    Renamed(DeviceRecord),
    Revoked(DeviceRecord),
    Deleted { device_id: String, deleted: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5DeviceData {
    List {
        devices: Vec<DeviceRecord>,
        sources: SourceGroups,
    },
    Detail(Option<DeviceRecord>),
    Command(D5DeviceCommandOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D5SetupData {
    pub setup: SetupInfo,
    pub ca_certificate: Option<CaCertificate>,
    pub peers: Vec<PeerSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5PeerAdminEvent {
    Peers(Vec<PeerSummary>),
    Peer(PeerSummary),
    ServerRotation(ServerRotation),
    EndpointHints(Vec<EndpointChangeHint>),
    /// The actual one-time `PeerDelivery` moved through the separate bounded
    /// one-shot channel; this event contains only public metadata.
    DeliveryReady {
        peer: PeerSummary,
    },
    Error {
        message: RedactedText,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D5GatewayControlResponse {
    pub request: GatewayControlRequest,
    pub outcome: Option<GatewayControlOutcome>,
    pub error: Option<RedactedText>,
}

/// Typed read-only doctor response. `report` is the engine compatibility
/// doctor mapped 1:1 after redaction; `error` is an honest query failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D5GatewayDoctorResponse {
    pub transport: TransportId,
    pub report: Option<GatewayDoctorReport>,
    pub error: Option<RedactedText>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5GatewayStatusEvent {
    Status(Box<GatewayUiStatus>),
    Error { message: RedactedText },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum D5BridgeEvent {
    Device(Box<D5DeviceData>),
    DeviceError { message: RedactedText },
    GatewayStatus(D5GatewayStatusEvent),
    GatewayControl(Box<D5GatewayControlResponse>),
    GatewayDoctor(Box<D5GatewayDoctorResponse>),
    Setup(Option<Box<D5SetupData>>),
    SetupError { message: RedactedText },
    PeerAdmin(D5PeerAdminEvent),
}
