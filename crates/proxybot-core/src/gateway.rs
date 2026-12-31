//! Gateway transport-neutral snapshot and the read-only UI status view.
//!
//! These are pure DTOs: no socket, process, filesystem or runtime types cross
//! this boundary. `GatewaySnapshot` is the engine-facing form; the
//! `GatewayUiStatus` family is the `/api/gateway/status` JSON contract.

use std::collections::BTreeSet;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::flow::{
    EvidenceFreshness, FlowClass, FlowClassCounter, FlowEvidenceCounters, FlowEvidenceSummary,
};
use crate::identity::PeerIdentity;
use crate::traffic::{TrafficObservability, TrafficPolicy};

pub const PEER_ONLINE_WINDOW_MS: i64 = 180_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportId {
    SingBox,
    WireGuard,
}

impl TransportId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SingBox => "singbox",
            Self::WireGuard => "wireguard",
        }
    }

    /// Lifecycle stage of this transport. The stage is metadata, not a
    /// capability: it never makes a backend the Release default.
    pub const fn maturity(self) -> TransportMaturity {
        match self {
            Self::SingBox => TransportMaturity::BetaCompatibility,
            Self::WireGuard => TransportMaturity::ReleaseCandidateOptIn,
        }
    }

    /// Canonical user-facing label shared by docs, CLI help, doctor and UI.
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::SingBox => "SingBox (Beta compatibility)",
            Self::WireGuard => "WireGuard (Release Candidate, opt-in)",
        }
    }

    /// Short explanation for help/doctor output. Never claims that the
    /// default Release no longer needs sing-box: the legacy default remains
    /// SingBox until the MIN-26 GA decision.
    pub const fn maturity_summary(self) -> &'static str {
        match self {
            Self::SingBox => {
                "Beta compatibility backend: root, macOS TUN/pf, launchd and a separately installed GPL-3.0 sing-box binary (not bundled); legacy default until the MIN-26 GA decision"
            }
            Self::WireGuard => {
                "Release Candidate opt-in backend: Rust-native WireGuard, no root/TUN/pf/sing-box; selected only with explicit --transport wireguard until the MIN-26 GA decision"
            }
        }
    }
}

/// Lifecycle stage of a Gateway transport. Kept separate from `Capability`
/// because stages describe release status, not platform requirements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportMaturity {
    /// Existing TUN + sing-box compatibility path, explicitly Beta.
    BetaCompatibility,
    /// Rust-native WireGuard path before its MIN-26 GA decision; opt-in only.
    ReleaseCandidateOptIn,
}

impl TransportMaturity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BetaCompatibility => "beta_compatibility",
            Self::ReleaseCandidateOptIn => "release_candidate_opt_in",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BetaCompatibility => "Beta compatibility",
            Self::ReleaseCandidateOptIn => "Release Candidate (opt-in)",
        }
    }
}

/// A capability is a property of the transport contract, not a statement that
/// a not-yet-implemented backend is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    RequiresRoot,
    UsesTun,
    UsesPf,
    UsesLaunchd,
    RequiresExternalBinary,
    SupportsBlockQuic,
    SupportsUnprivileged,
    SupportsTransportConfirmedIdentity,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TransportCapabilities {
    items: BTreeSet<Capability>,
}

impl TransportCapabilities {
    pub fn new(items: impl IntoIterator<Item = Capability>) -> Self {
        Self {
            items: items.into_iter().collect(),
        }
    }

    pub fn contains(&self, capability: Capability) -> bool {
        self.items.contains(&capability)
    }

    /// SingBox Beta compatibility backend: root, TUN/pf, launchd and a
    /// separately installed external GPL-3.0 sing-box binary. No
    /// transport-confirmed identity. It remains the legacy default only
    /// until the MIN-26 GA decision; this does not claim Release is free of
    /// the sing-box prerequisite yet.
    pub fn singbox() -> Self {
        Self::new([
            Capability::RequiresRoot,
            Capability::UsesTun,
            Capability::UsesPf,
            Capability::UsesLaunchd,
            Capability::RequiresExternalBinary,
            Capability::SupportsBlockQuic,
        ])
    }

    /// Native WireGuard runtime (Release Candidate, opt-in until MIN-26):
    /// unprivileged and transport-confirmed peer identity; no root, TUN/pf,
    /// launchd or external binary. QUIC policy is not claimed by these
    /// capabilities.
    pub fn wireguard_contract() -> Self {
        Self::new([
            Capability::SupportsUnprivileged,
            Capability::SupportsTransportConfirmedIdentity,
        ])
    }

    pub fn for_transport(id: TransportId) -> Self {
        match id {
            TransportId::SingBox => Self::singbox(),
            TransportId::WireGuard => Self::wireguard_contract(),
        }
    }
}

impl FromIterator<Capability> for TransportCapabilities {
    fn from_iter<T: IntoIterator<Item = Capability>>(iter: T) -> Self {
        Self::new(iter)
    }
}

/// Transport-neutral peer metadata consumed by UI/storage. For native
/// WireGuard, `transport_peer_id` carries the client public key. TUN peers
/// leave it unset and carry a source IP instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerContext {
    pub transport: TransportId,
    #[serde(default)]
    pub transport_peer_id: Option<String>,
    #[serde(default)]
    pub tunnel_addr: Option<IpAddr>,
    #[serde(default)]
    pub source_ip: Option<IpAddr>,
    pub identity: PeerIdentity,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub last_handshake_at_ms: Option<i64>,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    #[serde(default)]
    pub last_error: Option<String>,
}

impl PeerContext {
    pub fn unknown(transport: TransportId) -> Self {
        Self {
            transport,
            transport_peer_id: None,
            tunnel_addr: None,
            source_ip: None,
            identity: PeerIdentity::Unknown,
            display_name: None,
            last_handshake_at_ms: None,
            rx_bytes: 0,
            tx_bytes: 0,
            last_error: None,
        }
    }

    pub fn inferred_source_ip(transport: TransportId, source_ip: IpAddr) -> Self {
        Self {
            source_ip: Some(source_ip),
            identity: PeerIdentity::InferredSourceIp,
            ..Self::unknown(transport)
        }
    }

    /// Constructor for a transport-confirmed WireGuard peer context.
    pub fn wireguard_transport_confirmed(
        public_key: impl Into<String>,
        tunnel_addr: IpAddr,
    ) -> Self {
        Self {
            transport: TransportId::WireGuard,
            transport_peer_id: Some(public_key.into()),
            tunnel_addr: Some(tunnel_addr),
            source_ip: None,
            identity: PeerIdentity::TransportConfirmed,
            display_name: None,
            last_handshake_at_ms: None,
            rx_bytes: 0,
            tx_bytes: 0,
            last_error: None,
        }
    }

    pub fn with_display_name(mut self, display_name: impl Into<String>) -> Self {
        self.display_name = Some(display_name.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayHealth {
    Stopped,
    Starting,
    Running,
    Stopping,
    Exited,
    RecoveryFailed,
    Stale,
    Unsupported,
    Unknown,
}

impl GatewayHealth {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Exited => "exited",
            Self::RecoveryFailed => "recovery_failed",
            Self::Stale => "stale",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_persisted_state(value: &str) -> Self {
        match value {
            "stopped" => Self::Stopped,
            "starting" => Self::Starting,
            "running" => Self::Running,
            "stopping" => Self::Stopping,
            "exited" => Self::Exited,
            "recovery_failed" => Self::RecoveryFailed,
            "stale" => Self::Stale,
            "unsupported" => Self::Unsupported,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayLifecycleSnapshot {
    pub instance_id: String,
    pub supervisor_pid: u32,
    pub child_pid: Option<u32>,
    pub started_at: i64,
    pub last_heartbeat_at: i64,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub exit_reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayRecoverySnapshot {
    pub status: String,
    pub errors: Vec<String>,
}

/// Typed, transport-neutral snapshot for UI/storage. It deliberately carries
/// no sing-box config, TUN name, pf anchor or WireGuard key types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySnapshot {
    pub transport: TransportId,
    pub capabilities: TransportCapabilities,
    pub health: GatewayHealth,
    pub policy: TrafficPolicy,
    #[serde(default)]
    pub traffic: TrafficObservability,
    /// Aggregate-only L3/L4 observation summary. Never carries per-flow
    /// records, endpoints or payload bytes.
    #[serde(default)]
    pub flow_evidence: FlowEvidenceSummary,
    /// Capture open/read/worker failure for the observation source, if any.
    #[serde(default)]
    pub flow_capture_error: Option<String>,
    pub peers: Vec<PeerContext>,
    pub lifecycle: Option<GatewayLifecycleSnapshot>,
    pub recovery: GatewayRecoverySnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayStatus {
    pub transport: TransportId,
    pub health: GatewayHealth,
    pub snapshot: Option<GatewaySnapshot>,
}

impl GatewayStatus {
    pub fn stopped(transport: TransportId) -> Self {
        Self {
            transport,
            health: GatewayHealth::Stopped,
            snapshot: None,
        }
    }
}

/// Typed Gateway control actions exposed to UI adapters. Recovery itself is
/// the supervisor's existing state machine (including stale-state recovery on
/// stop); this enum deliberately has no arbitrary process-restart action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GatewayControlAction {
    Start,
    Stop,
}

impl GatewayControlAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
        }
    }
}

/// Confirmation-bearing typed control request. Adapters must collect explicit
/// user confirmation and set `confirmed` only after that action; the engine
/// rejects unconfirmed start/stop requests instead of silently executing them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayControlRequest {
    pub action: GatewayControlAction,
    pub transport: TransportId,
    #[serde(default)]
    pub confirmed: bool,
}

impl GatewayControlRequest {
    pub fn start(transport: TransportId) -> Self {
        Self {
            action: GatewayControlAction::Start,
            transport,
            confirmed: false,
        }
    }

    pub fn stop(transport: TransportId) -> Self {
        Self {
            action: GatewayControlAction::Stop,
            transport,
            confirmed: false,
        }
    }

    /// Mark a request as explicitly confirmed after the UI confirmation step.
    pub fn confirm(mut self) -> Self {
        self.confirmed = true;
        self
    }
}

/// Typed result of a Gateway control command. It reports only the provider's
/// actual lifecycle outcome; `None` instance/pid fields are never invented,
/// and callers must re-query `GatewayStatus` for health/counters/recovery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GatewayControlOutcome {
    Started {
        transport: TransportId,
        instance_id: Option<String>,
        supervisor_pid: Option<u32>,
        delegated_to_launchd: bool,
        warnings: Vec<String>,
    },
    Stopped {
        transport: TransportId,
        already_stopped: bool,
        stale_recovery: bool,
        warnings: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightReport {
    pub transport: TransportId,
    pub ready: bool,
    pub capabilities: TransportCapabilities,
    pub issues: Vec<String>,
}

impl PreflightReport {
    pub fn ready(transport: TransportId, capabilities: TransportCapabilities) -> Self {
        Self {
            transport,
            ready: true,
            capabilities,
            issues: Vec::new(),
        }
    }

    pub fn not_ready(
        transport: TransportId,
        capabilities: TransportCapabilities,
        issue: impl Into<String>,
    ) -> Self {
        Self {
            transport,
            ready: false,
            capabilities,
            issues: vec![issue.into()],
        }
    }
}

// ---------------------------------------------------------------------------
// `/api/gateway/status` read model (copied contract from Lite gateway_ui.rs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayPathPolicyView {
    pub handling: String,
    pub inspection: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayTrafficPolicyView {
    pub http: GatewayPathPolicyView,
    pub https: GatewayPathPolicyView,
    #[serde(default)]
    pub tcp_other: GatewayPathPolicyView,
    pub dns: GatewayPathPolicyView,
    pub udp: GatewayPathPolicyView,
    pub quic: GatewayPathPolicyView,
    #[serde(default)]
    pub ipv4_other: GatewayPathPolicyView,
    pub ipv6: GatewayPathPolicyView,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayCountersView {
    pub http_captured: Option<u64>,
    pub https_captured: Option<u64>,
    pub dns_queries: Option<u64>,
    pub dns_relayed: Option<u64>,
    pub dns_direct: Option<u64>,
    pub dns_failures: Option<u64>,
    pub udp_direct: Option<u64>,
    pub udp_blocked: Option<u64>,
    pub quic_direct: Option<u64>,
    pub quic_blocked: Option<u64>,
    pub ipv6_dropped: Option<u64>,
    pub other_dropped: Option<u64>,
    pub rejected_packets: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayTrafficView {
    pub policy: GatewayTrafficPolicyView,
    pub counters: GatewayCountersView,
    pub counters_status: String,
    pub updated_at_ms: Option<i64>,
}

/// Fixed evidence-scope label for the current payload-free L3/L4 collector.
pub const FLOW_EVIDENCE_SCOPE: &str = "l3_l4_metadata_only";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayFlowCountersView {
    #[serde(default)]
    pub l3_packets: Option<u64>,
    #[serde(default)]
    pub l3_bytes: Option<u64>,
    #[serde(default)]
    pub l4_flows: Option<u64>,
    #[serde(default)]
    pub l4_packets: Option<u64>,
    #[serde(default)]
    pub l4_bytes: Option<u64>,
    /// Aggregate per-class observations only; never per-flow endpoints,
    /// ports or payload. Empty means unknown/unavailable.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub per_class: std::collections::BTreeMap<FlowClass, FlowClassCounter>,
}

impl From<&FlowEvidenceCounters> for GatewayFlowCountersView {
    fn from(counters: &FlowEvidenceCounters) -> Self {
        Self {
            l3_packets: counters.l3_packets,
            l3_bytes: counters.l3_bytes,
            l4_flows: counters.l4_flows,
            l4_packets: counters.l4_packets,
            l4_bytes: counters.l4_bytes,
            per_class: counters.per_class.clone(),
        }
    }
}

fn default_flow_freshness() -> String {
    "unknown".into()
}

fn default_flow_scope() -> String {
    "unknown".into()
}

/// Aggregate-only flow evidence view for `/api/gateway/status` and Desktop.
/// It can report freshness, aggregate counters, aggregate timestamp and a
/// capture error, but has no record/endpoint/payload field. `scope` and
/// `application_plaintext` keep the UI contract explicit: L3/L4 metadata
/// observation is not application plaintext or a forwarding/decryption claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayFlowEvidenceView {
    #[serde(default = "default_flow_freshness")]
    pub freshness: String,
    #[serde(default)]
    pub counters: GatewayFlowCountersView,
    #[serde(default)]
    pub updated_at_ms: Option<i64>,
    #[serde(default)]
    pub capture_error: Option<String>,
    #[serde(default = "default_flow_scope")]
    pub scope: String,
    #[serde(default)]
    pub application_plaintext: bool,
}

impl Default for GatewayFlowEvidenceView {
    fn default() -> Self {
        Self {
            freshness: default_flow_freshness(),
            counters: GatewayFlowCountersView::default(),
            updated_at_ms: None,
            capture_error: None,
            scope: default_flow_scope(),
            application_plaintext: false,
        }
    }
}

pub fn gateway_flow_evidence_view(
    summary: &FlowEvidenceSummary,
    capture_error: Option<&str>,
    alive: bool,
) -> GatewayFlowEvidenceView {
    let freshness = if !alive && summary.freshness == EvidenceFreshness::Live {
        EvidenceFreshness::Stale
    } else {
        summary.freshness
    };
    GatewayFlowEvidenceView {
        freshness: freshness.as_str().into(),
        counters: GatewayFlowCountersView::from(&summary.counters),
        updated_at_ms: summary.updated_at_ms,
        capture_error: capture_error.map(str::to_string),
        scope: FLOW_EVIDENCE_SCOPE.into(),
        application_plaintext: false,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayPeerView {
    pub transport: String,
    pub identity: String,
    pub transport_peer_id: Option<String>,
    pub tunnel_addr: Option<String>,
    pub source_ip: Option<String>,
    pub display_name: Option<String>,
    pub last_handshake_at_ms: Option<i64>,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub last_error: Option<String>,
    /// True only while the daemon/runtime is live, health is running, and the
    /// last handshake is within `peer_online_window_ms`. A freshness heuristic,
    /// not proof of an active flow.
    pub online: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayLifecycleView {
    pub instance_id: String,
    pub supervisor_pid: u32,
    pub child_pid: Option<u32>,
    pub started_at_ms: i64,
    pub last_heartbeat_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayRecoveryView {
    pub status: String,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayTimelineEntry {
    pub at_ms: i64,
    pub kind: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayRequestedPolicyView {
    pub block_quic: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayUiStatus {
    pub supported: bool,
    pub available: bool,
    /// `wireguard_daemon`, `singbox_supervisor`, `none` or `unsupported`.
    pub source: String,
    pub transport: Option<String>,
    pub health: String,
    pub listen_endpoint: Option<String>,
    pub requested_policy: GatewayRequestedPolicyView,
    pub traffic: Option<GatewayTrafficView>,
    /// Aggregate-only L3/L4 observation view; never per-flow endpoints or payload.
    #[serde(default)]
    pub flow_evidence: GatewayFlowEvidenceView,
    pub peers: Vec<GatewayPeerView>,
    pub lifecycle: Option<GatewayLifecycleView>,
    pub recovery: GatewayRecoveryView,
    pub state_updated_at_ms: Option<i64>,
    pub timeline: Vec<GatewayTimelineEntry>,
    pub error: Option<String>,
    pub peer_online_window_ms: i64,
}

/// The exact "empty" status Lite returns when no gateway state exists.
pub fn empty_gateway_status(
    supported: bool,
    source: &str,
    health: &str,
    error: Option<String>,
) -> GatewayUiStatus {
    GatewayUiStatus {
        supported,
        available: false,
        source: source.into(),
        transport: None,
        health: health.into(),
        listen_endpoint: None,
        requested_policy: GatewayRequestedPolicyView::default(),
        traffic: None,
        flow_evidence: GatewayFlowEvidenceView::default(),
        peers: Vec::new(),
        lifecycle: None,
        recovery: GatewayRecoveryView::default(),
        state_updated_at_ms: None,
        timeline: Vec::new(),
        error,
        peer_online_window_ms: PEER_ONLINE_WINDOW_MS,
    }
}

/// The non-macOS `/api/gateway/status` contract.
pub fn unsupported_gateway_status() -> GatewayUiStatus {
    empty_gateway_status(
        false,
        "unsupported",
        "unsupported",
        Some(
            "Gateway is supported on macOS only; explicit HTTP proxy mode is available on this platform."
                .into(),
        ),
    )
}

pub fn gateway_path_policy_view(
    policy: crate::traffic::TrafficPathPolicy,
) -> GatewayPathPolicyView {
    GatewayPathPolicyView {
        handling: policy.handling.as_str().into(),
        inspection: policy.inspection.as_str().into(),
    }
}

pub fn gateway_traffic_policy_view(
    policy: &crate::traffic::TransportTrafficPolicy,
) -> GatewayTrafficPolicyView {
    GatewayTrafficPolicyView {
        http: gateway_path_policy_view(policy.http),
        https: gateway_path_policy_view(policy.https),
        tcp_other: gateway_path_policy_view(policy.tcp_other),
        dns: gateway_path_policy_view(policy.dns),
        udp: gateway_path_policy_view(policy.udp),
        quic: gateway_path_policy_view(policy.quic),
        ipv4_other: gateway_path_policy_view(policy.ipv4_other),
        ipv6: gateway_path_policy_view(policy.ipv6),
    }
}

pub fn gateway_counters_view(counters: &crate::traffic::TrafficCounters) -> GatewayCountersView {
    GatewayCountersView {
        http_captured: counters.http_captured,
        https_captured: counters.https_captured,
        dns_queries: counters.dns_queries,
        dns_relayed: counters.dns_relayed,
        dns_direct: counters.dns_direct,
        dns_failures: counters.dns_failures,
        udp_direct: counters.udp_direct,
        udp_blocked: counters.udp_blocked,
        quic_direct: counters.quic_direct,
        quic_blocked: counters.quic_blocked,
        ipv6_dropped: counters.ipv6_dropped,
        other_dropped: counters.other_dropped,
        rejected_packets: counters.rejected_packets,
    }
}

pub fn gateway_traffic_view(traffic: &TrafficObservability) -> GatewayTrafficView {
    GatewayTrafficView {
        policy: gateway_traffic_policy_view(&traffic.policy),
        counters: gateway_counters_view(&traffic.counters),
        counters_status: traffic.counters_status.as_str().into(),
        updated_at_ms: traffic.updated_at_ms,
    }
}

/// Peer online is a freshness heuristic: alive + healthy + handshake within
/// `PEER_ONLINE_WINDOW_MS` (inclusive). Never proof of an active flow.
pub fn peer_is_online(
    alive: bool,
    health: GatewayHealth,
    last_handshake_at_ms: Option<i64>,
    now_ms: i64,
) -> bool {
    alive
        && health == GatewayHealth::Running
        && last_handshake_at_ms.is_some_and(|at| now_ms.saturating_sub(at) <= PEER_ONLINE_WINDOW_MS)
}

fn gateway_peer_view(
    peer: &PeerContext,
    alive: bool,
    health: GatewayHealth,
    now_ms: i64,
) -> GatewayPeerView {
    GatewayPeerView {
        transport: peer.transport.as_str().into(),
        identity: peer.identity.as_str().into(),
        transport_peer_id: peer.transport_peer_id.clone(),
        tunnel_addr: peer.tunnel_addr.map(|ip| ip.to_string()),
        source_ip: peer.source_ip.map(|ip| ip.to_string()),
        display_name: peer.display_name.clone(),
        last_handshake_at_ms: peer.last_handshake_at_ms,
        rx_bytes: peer.rx_bytes,
        tx_bytes: peer.tx_bytes,
        last_error: peer.last_error.clone(),
        online: peer_is_online(alive, health, peer.last_handshake_at_ms, now_ms),
    }
}

fn peer_label(peer: &GatewayPeerView) -> String {
    if let Some(name) = peer.display_name.as_deref().filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    if let Some(tunnel) = peer.tunnel_addr.as_deref() {
        return format!("peer {tunnel}");
    }
    if let Some(key) = peer.transport_peer_id.as_deref() {
        let short: String = key.chars().take(12).collect();
        return format!("peer {short}…");
    }
    "peer".into()
}

fn push_timeline(
    timeline: &mut Vec<GatewayTimelineEntry>,
    at_ms: i64,
    kind: &str,
    detail: impl Into<String>,
) {
    if at_ms > 0 {
        timeline.push(GatewayTimelineEntry {
            at_ms,
            kind: kind.into(),
            detail: detail.into(),
        });
    }
}

impl GatewayUiStatus {
    /// Pure projection from a snapshot, matching Lite's `gateway_ui::from_snapshot`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_snapshot(
        source: &str,
        snapshot: &GatewaySnapshot,
        listen_endpoint: Option<String>,
        state_updated_at_ms: Option<i64>,
        error: Option<String>,
        now_ms: i64,
        alive: bool,
    ) -> Self {
        let health = snapshot.health;
        let traffic = gateway_traffic_view(&snapshot.traffic);
        let flow_evidence = gateway_flow_evidence_view(
            &snapshot.flow_evidence,
            snapshot.flow_capture_error.as_deref(),
            alive,
        );
        let peers: Vec<GatewayPeerView> = snapshot
            .peers
            .iter()
            .map(|peer| gateway_peer_view(peer, alive, health, now_ms))
            .collect();
        let lifecycle = snapshot
            .lifecycle
            .as_ref()
            .map(|lifecycle| GatewayLifecycleView {
                instance_id: lifecycle.instance_id.clone(),
                supervisor_pid: lifecycle.supervisor_pid,
                child_pid: lifecycle.child_pid,
                started_at_ms: lifecycle.started_at,
                last_heartbeat_at_ms: lifecycle.last_heartbeat_at,
            });
        let recovery = GatewayRecoveryView {
            status: snapshot.recovery.status.clone(),
            errors: snapshot.recovery.errors.clone(),
        };
        let mut timeline = Vec::new();
        if let Some(lifecycle) = snapshot.lifecycle.as_ref() {
            push_timeline(
                &mut timeline,
                lifecycle.started_at,
                "instance_started",
                format!("Instance {} started", lifecycle.instance_id),
            );
        }
        if let Some(updated) = state_updated_at_ms {
            push_timeline(
                &mut timeline,
                updated,
                "state_updated",
                "Gateway state updated",
            );
        }
        if let Some(updated) = snapshot.traffic.updated_at_ms {
            push_timeline(
                &mut timeline,
                updated,
                "counters_updated",
                format!(
                    "Traffic counters updated ({})",
                    snapshot.traffic.counters_status.as_str()
                ),
            );
        }
        for peer in &peers {
            if let Some(at) = peer.last_handshake_at_ms {
                push_timeline(
                    &mut timeline,
                    at,
                    "peer_handshake",
                    format!("WireGuard handshake: {}", peer_label(peer)),
                );
            }
        }
        if let Some(message) = error.as_deref() {
            if let Some(updated) = state_updated_at_ms {
                push_timeline(&mut timeline, updated, "error", message.to_string());
            }
        }
        timeline.sort_by_key(|entry| std::cmp::Reverse(entry.at_ms));
        GatewayUiStatus {
            supported: true,
            available: true,
            source: source.into(),
            transport: Some(snapshot.transport.as_str().into()),
            health: health.as_str().into(),
            listen_endpoint,
            requested_policy: GatewayRequestedPolicyView {
                block_quic: snapshot.policy.block_quic,
            },
            traffic: Some(traffic),
            flow_evidence,
            peers,
            lifecycle,
            recovery,
            state_updated_at_ms,
            timeline,
            error,
            peer_online_window_ms: PEER_ONLINE_WINDOW_MS,
        }
    }
}

/// Map a live WireGuard snapshot health to the persisted-state naming rule
/// used by `/api/gateway/status` (`alive == false` reports `stale`).
pub fn wireguard_health_for_view(alive: bool, persisted_health: &str) -> GatewayHealth {
    if alive {
        GatewayHealth::from_persisted_state(persisted_health)
    } else {
        GatewayHealth::Stale
    }
}

/// Ensure a snapshot's live counters are downgraded to `stale` once the
/// runtime is no longer alive or healthy. Matches Lite's wireguard record
/// projection; other counter statuses are untouched.
pub fn normalize_snapshot_freshness(snapshot: &mut GatewaySnapshot, alive: bool) {
    let health = if alive {
        snapshot.health
    } else {
        GatewayHealth::Stale
    };
    if !alive {
        snapshot.health = GatewayHealth::Stale;
    }
    snapshot.traffic.mark_stale_if_not_running(alive, health);
    if !alive {
        snapshot.flow_evidence.mark_stale_if_live();
    }
}

#[cfg(test)]
mod transport_maturity_tests {
    use super::*;

    #[test]
    fn maturity_labels_distinguish_beta_compatibility_from_rc_opt_in() {
        assert_eq!(
            TransportId::SingBox.maturity(),
            TransportMaturity::BetaCompatibility
        );
        assert_eq!(
            TransportId::WireGuard.maturity(),
            TransportMaturity::ReleaseCandidateOptIn
        );
        assert_eq!(
            TransportId::SingBox.display_label(),
            "SingBox (Beta compatibility)"
        );
        assert_eq!(
            TransportId::WireGuard.display_label(),
            "WireGuard (Release Candidate, opt-in)"
        );
        assert_eq!(
            TransportId::SingBox.maturity().as_str(),
            "beta_compatibility"
        );
        assert_eq!(
            TransportId::WireGuard.maturity().as_str(),
            "release_candidate_opt_in"
        );
        let singbox = TransportId::SingBox.maturity_summary();
        for needle in ["root", "TUN/pf", "GPL-3.0", "not bundled", "legacy default"] {
            assert!(singbox.contains(needle), "missing {needle}: {singbox}");
        }
        let wireguard = TransportId::WireGuard.maturity_summary();
        for needle in [
            "Release Candidate opt-in",
            "no root/TUN/pf/sing-box",
            "--transport wireguard",
        ] {
            assert!(wireguard.contains(needle), "missing {needle}: {wireguard}");
        }
        assert!(singbox.contains("MIN-26"));
        assert!(wireguard.contains("MIN-26"));
        assert!(!singbox.contains("Release default is WireGuard"));
        assert!(!wireguard.contains("Release default"));
    }
}
