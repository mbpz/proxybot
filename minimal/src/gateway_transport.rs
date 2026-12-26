//! Transport-neutral Gateway boundary and its two explicit backends.
//!
//! [`SingBoxTransport`] remains the legacy default. [`WireGuardTransport`] is
//! the real Rust-native, opt-in backend added in GW-R2; switching the default
//! remains a MIN-26 GA decision.

use crate::gateway_run;
use crate::launchd;
use crate::singbox_config;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::IpAddr;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Current default until the MIN-26 GA decision. Do not flip to WireGuard in R1.
#[allow(dead_code)]
pub const LEGACY_DEFAULT_TRANSPORT: TransportId = TransportId::SingBox;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportId {
    SingBox,
    WireGuard,
}

/// A capability is a property of the transport contract, not a statement that
/// a not-yet-implemented backend is available. See [`TransportCapabilities`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    RequiresRoot,
    UsesTun,
    UsesPf,
    UsesLaunchd,
    RequiresExternalBinary,
    SupportsBlockQuic,
    /// Native WireGuard (GW-R2) runs without root/TUN/pf.
    SupportsUnprivileged,
    /// Target contract for WireGuard public-key/tunnel-address identity.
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

    /// The current compatibility backend: root, TUN/pf, launchd, and external
    /// sing-box binary; all peer identity metadata is inferred from TUN source
    /// IP, never transport-confirmed.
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

    /// Capabilities of the native WireGuard runtime: unprivileged and
    /// transport-confirmed peer identity. QUIC policy is not claimed here.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerIdentity {
    /// No source identity is known (for example an unregistered TUN source).
    Unknown,
    /// Identity inferred from TUN source IP/CIDR metadata. This is not proof of
    /// a device or user and remains the current sing-box behaviour.
    InferredSourceIp,
    /// Identity confirmed by the WireGuard handshake (peer public key and
    /// tunnel address). Not produced by SingBoxTransport.
    TransportConfirmed,
}

impl PeerIdentity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::InferredSourceIp => "inferred",
            Self::TransportConfirmed => "confirmed",
        }
    }
}

/// Transport-neutral peer metadata consumed by UI/storage. `transport_peer_id`
/// is an opaque transport-confirmed identifier; for native WireGuard it
/// carries the client public key. TUN source-IP peers leave it unset.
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

impl From<crate::gateway_handoff::PeerContext> for PeerContext {
    fn from(context: crate::gateway_handoff::PeerContext) -> Self {
        let transport = match context.transport {
            crate::gateway_handoff::HandoffTransport::SingBox => TransportId::SingBox,
            crate::gateway_handoff::HandoffTransport::WireGuard => TransportId::WireGuard,
        };
        let identity = match context.identity {
            crate::gateway_handoff::PeerIdentity::Unknown => PeerIdentity::Unknown,
            crate::gateway_handoff::PeerIdentity::InferredSourceIp => {
                PeerIdentity::InferredSourceIp
            }
            crate::gateway_handoff::PeerIdentity::TransportConfirmed => {
                PeerIdentity::TransportConfirmed
            }
        };
        Self {
            transport,
            transport_peer_id: context.transport_peer_id,
            tunnel_addr: context.tunnel_addr,
            source_ip: context.source_ip,
            identity,
            display_name: context.display_name,
            last_handshake_at_ms: None,
            rx_bytes: 0,
            tx_bytes: 0,
            last_error: None,
        }
    }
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

/// A typed handoff request passed from a WireGuard stream to the local MITM
/// adapter. R2 carries the PeerContext only to this interface; final
/// authenticated capture ingress is MIN-19, so no spoofable proxy header is
/// added to claim a trusted capture identity here.
#[derive(Debug, Clone)]
pub struct HandoffRequest {
    pub peer: PeerContext,
    pub destination: SocketAddr,
}

pub trait HandoffStream: Read + Write + Send {
    fn set_nonblocking_mode(&mut self, nonblocking: bool) -> std::io::Result<()>;
}

pub trait PeerHandoff: Send + Sync {
    fn connect(&self, request: &HandoffRequest) -> std::io::Result<Box<dyn HandoffStream>>;
}

/// Transport-neutral traffic policy. R1 supports the existing block-QUIC
/// switch; later policy fields belong here, not in backend-specific structs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficPolicy {
    #[serde(default)]
    pub block_quic: bool,
}

impl TrafficPolicy {
    pub const fn new(block_quic: bool) -> Self {
        Self { block_quic }
    }
}

/// Effective traffic handling policy exposed by a transport. These values are
/// descriptive claims about the running backend, not a promise of protocol
/// decryption or inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficHandling {
    /// Traffic reaches the local HTTP/HTTPS capture/MITM path.
    Captured,
    /// Forwarded directly (not captured, not inspected).
    Direct,
    /// DNS is relayed by the native transport to a configured upstream.
    Relay,
    /// Dropped by an explicit fail-closed policy or block rule.
    Blocked,
    /// This transport does not implement the path; no direct/relayed claim.
    Unsupported,
    /// No truthful answer is available (for example legacy state).
    Unknown,
}

impl TrafficHandling {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Captured => "captured",
            Self::Direct => "direct",
            Self::Relay => "relay",
            Self::Blocked => "blocked",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficInspection {
    Inspected,
    Uninspected,
    Unknown,
}

impl TrafficInspection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inspected => "inspected",
            Self::Uninspected => "uninspected",
            Self::Unknown => "unknown",
        }
    }
}

/// Handling plus inspection for one traffic class. QUIC and DNS are always
/// `Uninspected`; this release does not decrypt or inspect them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficPathPolicy {
    pub handling: TrafficHandling,
    pub inspection: TrafficInspection,
}

impl Default for TrafficPathPolicy {
    fn default() -> Self {
        Self::unknown()
    }
}

impl TrafficPathPolicy {
    pub const fn captured() -> Self {
        Self {
            handling: TrafficHandling::Captured,
            inspection: TrafficInspection::Inspected,
        }
    }

    pub const fn direct() -> Self {
        Self {
            handling: TrafficHandling::Direct,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn relay() -> Self {
        Self {
            handling: TrafficHandling::Relay,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn blocked() -> Self {
        Self {
            handling: TrafficHandling::Blocked,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn unsupported() -> Self {
        Self {
            handling: TrafficHandling::Unsupported,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn unknown() -> Self {
        Self {
            handling: TrafficHandling::Unknown,
            inspection: TrafficInspection::Unknown,
        }
    }

    pub fn summary(&self) -> String {
        format!("{}/{}", self.handling.as_str(), self.inspection.as_str())
    }
}

/// Explicit effective policy for the non-HTTP and HTTP traffic classes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransportTrafficPolicy {
    #[serde(default)]
    pub http: TrafficPathPolicy,
    #[serde(default)]
    pub https: TrafficPathPolicy,
    #[serde(default)]
    pub dns: TrafficPathPolicy,
    #[serde(default)]
    pub udp: TrafficPathPolicy,
    #[serde(default)]
    pub quic: TrafficPathPolicy,
    #[serde(default)]
    pub ipv6: TrafficPathPolicy,
}

impl Default for TransportTrafficPolicy {
    fn default() -> Self {
        Self::unknown()
    }
}

impl TransportTrafficPolicy {
    pub fn unknown() -> Self {
        Self {
            http: TrafficPathPolicy::unknown(),
            https: TrafficPathPolicy::unknown(),
            dns: TrafficPathPolicy::unknown(),
            udp: TrafficPathPolicy::unknown(),
            quic: TrafficPathPolicy::unknown(),
            ipv6: TrafficPathPolicy::unknown(),
        }
    }

    /// sing-box compatibility backend: TCP/80 and TCP/443 enter capture;
    /// DNS and other UDP are direct (uninspected); UDP/443 is direct unless
    /// `block_quic` is set, in which case it is explicitly blocked (never
    /// reported as direct). IPv6 is not claimed as captured/direct.
    pub fn singbox(block_quic: bool) -> Self {
        Self {
            http: TrafficPathPolicy::captured(),
            https: TrafficPathPolicy::captured(),
            dns: TrafficPathPolicy::direct(),
            udp: TrafficPathPolicy::direct(),
            quic: if block_quic {
                TrafficPathPolicy::blocked()
            } else {
                TrafficPathPolicy::direct()
            },
            ipv6: TrafficPathPolicy::unsupported(),
        }
    }

    /// Native WireGuard GW-R5 policy: IPv4 TCP/80 and TCP/443 enter capture;
    /// UDP/53 to the server tunnel address is relayed to the configured
    /// upstream DNS server; all other UDP (including QUIC/UDP 443) and IPv6
    /// are fail-closed blocked and never inspected. No direct UDP NAT path is
    /// claimed.
    pub fn wireguard() -> Self {
        Self {
            http: TrafficPathPolicy::captured(),
            https: TrafficPathPolicy::captured(),
            dns: TrafficPathPolicy::relay(),
            udp: TrafficPathPolicy::blocked(),
            quic: TrafficPathPolicy::blocked(),
            ipv6: TrafficPathPolicy::blocked(),
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "http={} https={} dns={} udp={} quic={} ipv6={}",
            self.http.summary(),
            self.https.summary(),
            self.dns.summary(),
            self.udp.summary(),
            self.quic.summary(),
            self.ipv6.summary()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficCountersStatus {
    /// Counters come from a live native runtime sample.
    Live,
    /// Counters are a previous sample (for example a stopped/stale backend).
    Stale,
    /// The transport cannot provide truthful counters; fields stay null.
    Unknown,
    /// Counters are unavailable in this state.
    Unavailable,
}

impl TrafficCountersStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Truthful per-class counters. `None` means unknown/unavailable, never zero.
/// WireGuard fills every field; SingBox reports all `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficCounters {
    #[serde(default)]
    pub http_captured: Option<u64>,
    #[serde(default)]
    pub https_captured: Option<u64>,
    #[serde(default)]
    pub dns_queries: Option<u64>,
    #[serde(default)]
    pub dns_relayed: Option<u64>,
    #[serde(default)]
    pub dns_direct: Option<u64>,
    #[serde(default)]
    pub dns_failures: Option<u64>,
    #[serde(default)]
    pub udp_direct: Option<u64>,
    #[serde(default)]
    pub udp_blocked: Option<u64>,
    #[serde(default)]
    pub quic_direct: Option<u64>,
    #[serde(default)]
    pub quic_blocked: Option<u64>,
    #[serde(default)]
    pub ipv6_dropped: Option<u64>,
    #[serde(default)]
    pub other_dropped: Option<u64>,
    #[serde(default)]
    pub rejected_packets: Option<u64>,
}

fn count_text(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into())
}

impl TrafficCounters {
    pub fn summary(&self) -> String {
        format!(
            "http_captured={} https_captured={} dns_queries={} dns_relayed={} dns_direct={} dns_failures={} udp_direct={} udp_blocked={} quic_direct={} quic_blocked={} ipv6_dropped={} other_dropped={} rejected_packets={}",
            count_text(self.http_captured),
            count_text(self.https_captured),
            count_text(self.dns_queries),
            count_text(self.dns_relayed),
            count_text(self.dns_direct),
            count_text(self.dns_failures),
            count_text(self.udp_direct),
            count_text(self.udp_blocked),
            count_text(self.quic_direct),
            count_text(self.quic_blocked),
            count_text(self.ipv6_dropped),
            count_text(self.other_dropped),
            count_text(self.rejected_packets)
        )
    }
}

/// Unified policy + counter + freshness view used by both transports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficObservability {
    #[serde(default)]
    pub policy: TransportTrafficPolicy,
    #[serde(default)]
    pub counters: TrafficCounters,
    #[serde(default = "default_counters_status")]
    pub counters_status: TrafficCountersStatus,
    #[serde(default)]
    pub updated_at_ms: Option<i64>,
}

fn default_counters_status() -> TrafficCountersStatus {
    TrafficCountersStatus::Unknown
}

impl Default for TrafficObservability {
    fn default() -> Self {
        Self {
            policy: TransportTrafficPolicy::default(),
            counters: TrafficCounters::default(),
            counters_status: TrafficCountersStatus::Unknown,
            updated_at_ms: None,
        }
    }
}

impl TrafficObservability {
    /// SingBoxTransport cannot obtain truthful per-class counters from the
    /// external sing-box process: report null/unknown rather than fabricated
    /// zeroes. Its effective policy is still explicit.
    pub fn singbox(block_quic: bool) -> Self {
        Self {
            policy: TransportTrafficPolicy::singbox(block_quic),
            counters: TrafficCounters::default(),
            counters_status: TrafficCountersStatus::Unknown,
            updated_at_ms: None,
        }
    }

    /// WireGuard truthful runtime counters + effective fail-closed policy.
    pub fn wireguard(status: &crate::wireguard_runtime::WireGuardRuntimeStatus) -> Self {
        let counters_status = match status.health {
            GatewayHealth::Running => TrafficCountersStatus::Live,
            GatewayHealth::Stopped | GatewayHealth::Exited | GatewayHealth::Stale => {
                TrafficCountersStatus::Stale
            }
            GatewayHealth::Starting
            | GatewayHealth::Stopping
            | GatewayHealth::RecoveryFailed
            | GatewayHealth::Unsupported
            | GatewayHealth::Unknown => TrafficCountersStatus::Unavailable,
        };
        Self {
            policy: TransportTrafficPolicy::wireguard(),
            counters: TrafficCounters {
                http_captured: Some(status.http_captured),
                https_captured: Some(status.https_captured),
                dns_queries: Some(status.dns_queries),
                dns_relayed: Some(status.dns_relayed),
                dns_direct: Some(0),
                dns_failures: Some(status.dns_failures),
                udp_direct: Some(0),
                udp_blocked: Some(status.udp_blocked),
                quic_direct: Some(0),
                quic_blocked: Some(status.quic_blocked),
                ipv6_dropped: Some(status.ipv6_dropped),
                other_dropped: Some(status.other_dropped),
                rejected_packets: Some(status.rejected_packets),
            },
            counters_status,
            updated_at_ms: (status.traffic_updated_at_ms > 0)
                .then_some(status.traffic_updated_at_ms),
        }
    }

    pub fn policy_summary(&self) -> String {
        self.policy.summary()
    }

    pub fn counters_summary(&self) -> String {
        format!(
            "status={} updated_at_ms={} {}",
            self.counters_status.as_str(),
            self.updated_at_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into()),
            self.counters.summary()
        )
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
    /// A transport contract is declared but no implementation is available.
    Unsupported,
    Unknown,
}

impl GatewayHealth {
    pub fn as_str(self) -> &'static str {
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

/// Typed, transport-neutral snapshot for UI/storage. It deliberately has no
/// sing-box config, TUN name, pf anchor, or WireGuard key types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySnapshot {
    pub transport: TransportId,
    pub capabilities: TransportCapabilities,
    pub health: GatewayHealth,
    pub policy: TrafficPolicy,
    #[serde(default)]
    pub traffic: TrafficObservability,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TransportEvent {
    Started {
        transport: TransportId,
        instance_id: Option<String>,
    },
    Stopped {
        transport: TransportId,
    },
    StateChanged {
        transport: TransportId,
        health: GatewayHealth,
    },
    RecoveryFailed {
        transport: TransportId,
        errors: Vec<String>,
    },
}

impl TransportEvent {
    pub fn transport(&self) -> TransportId {
        match self {
            Self::Started { transport, .. }
            | Self::Stopped { transport }
            | Self::StateChanged { transport, .. }
            | Self::RecoveryFailed { transport, .. } => *transport,
        }
    }
}

/// The single seam new Gateway features must use. At most one transport may be
/// active for an instance; implementations enforce this in preflight/start.
pub trait GatewayTransport: Send + Sync {
    fn id(&self) -> TransportId;
    fn capabilities(&self) -> TransportCapabilities;
    fn preflight(&self, policy: &TrafficPolicy) -> Result<PreflightReport>;
    fn start(&self, policy: &TrafficPolicy) -> Result<TransportEvent>;
    fn stop(&self) -> Result<TransportEvent>;
    fn status(&self) -> Result<GatewayStatus>;
    fn snapshot(&self) -> Result<Option<GatewaySnapshot>>;
}

/// Backend-specific launch settings stay in the adapter, not in the contract.
#[derive(Debug, Clone)]
pub struct SingBoxOptions {
    pub singbox: Option<PathBuf>,
    pub tun: String,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
}

impl Default for SingBoxOptions {
    fn default() -> Self {
        Self {
            singbox: None,
            tun: "utun6".into(),
            client_ip: None,
            devices: None,
        }
    }
}

/// Explicit adapter for the existing sing-box + TUN + pf + launchd path.
#[derive(Debug, Clone, Default)]
pub struct SingBoxTransport {
    options: SingBoxOptions,
}

impl SingBoxTransport {
    pub fn new(options: SingBoxOptions) -> Self {
        Self { options }
    }

    /// Preserve the existing human-readable `gateway status` output while the
    /// typed contract is available through [`GatewayTransport::status`].
    pub fn print_status(&self) -> Result<()> {
        // Exercise the typed status path as well as the legacy rendering.
        let _ = self.status()?;
        gateway_run::status()
    }

    pub fn install_service(&self, args: launchd::InstallServiceArgs) -> Result<()> {
        launchd::install(args)
    }

    pub fn uninstall_service(&self) -> Result<()> {
        launchd::uninstall()
    }

    fn peer_contexts(&self) -> Vec<PeerContext> {
        if let Some(path) = self.options.devices.as_deref() {
            return singbox_config::load_devices(path)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|device| {
                    let ip = device.client_ip.parse::<IpAddr>().ok()?;
                    Some(
                        PeerContext::inferred_source_ip(TransportId::SingBox, ip)
                            .with_display_name(device.device_key),
                    )
                })
                .collect();
        }
        self.options
            .client_ip
            .as_deref()
            .and_then(|value| value.parse::<IpAddr>().ok())
            .map(|ip| vec![PeerContext::inferred_source_ip(TransportId::SingBox, ip)])
            .unwrap_or_default()
    }

    fn enrich_snapshot(&self, snapshot: &mut GatewaySnapshot) {
        snapshot.peers = self.peer_contexts();
        snapshot.traffic = TrafficObservability::singbox(snapshot.policy.block_quic);
    }
}

impl GatewayTransport for SingBoxTransport {
    fn id(&self) -> TransportId {
        TransportId::SingBox
    }

    fn capabilities(&self) -> TransportCapabilities {
        TransportCapabilities::singbox()
    }

    fn preflight(&self, policy: &TrafficPolicy) -> Result<PreflightReport> {
        let capabilities = self.capabilities();
        if policy.block_quic && !capabilities.contains(Capability::SupportsBlockQuic) {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "block_quic is not supported by this transport",
            ));
        }
        match gateway_run::preflight_singbox(self.options.singbox.as_deref()) {
            Ok(()) if crate::wireguard_daemon::is_running() => Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "WireGuard gateway is already running; stop it before starting sing-box",
            )),
            Ok(()) => Ok(PreflightReport::ready(self.id(), capabilities)),
            Err(error) => Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                format!("{error:#}"),
            )),
        }
    }

    fn start(&self, policy: &TrafficPolicy) -> Result<TransportEvent> {
        if crate::wireguard_daemon::is_running() {
            bail!("WireGuard gateway is already running; stop it before starting sing-box");
        }
        // `gateway_run::start` remains authoritative: it owns the start lock,
        // stale-state reconciliation and recovery ordering. Calling the
        // side-effect-free preflight first would incorrectly reject a start
        // that must first report or reconcile a failed previous instance.
        gateway_run::start(
            policy.block_quic,
            self.options.singbox.clone(),
            self.options.tun.clone(),
            self.options.client_ip.clone(),
            self.options.devices.clone(),
        )?;
        let instance_id = self
            .snapshot()?
            .and_then(|snapshot| snapshot.lifecycle)
            .map(|lifecycle| lifecycle.instance_id);
        Ok(TransportEvent::Started {
            transport: self.id(),
            instance_id,
        })
    }

    fn stop(&self) -> Result<TransportEvent> {
        gateway_run::stop()?;
        Ok(TransportEvent::Stopped {
            transport: self.id(),
        })
    }

    fn status(&self) -> Result<GatewayStatus> {
        let mut status = gateway_run::transport_status()?;
        if let Some(snapshot) = status.snapshot.as_mut() {
            self.enrich_snapshot(snapshot);
        }
        Ok(status)
    }

    fn snapshot(&self) -> Result<Option<GatewaySnapshot>> {
        let mut snapshot = gateway_run::transport_snapshot()?;
        if let Some(snapshot) = snapshot.as_mut() {
            self.enrich_snapshot(snapshot);
        }
        Ok(snapshot)
    }
}

/// Backend-specific launch settings for the native WireGuard runtime. Peer
/// state is the existing `wireguard_peer` JSON store; no secrets are copied
/// into this type.
#[derive(Debug, Clone)]
pub struct WireGuardOptions {
    pub state_path: PathBuf,
    pub bind_ip: IpAddr,
    /// `None` uses the persisted server listen port; `Some(0)` requests an
    /// ephemeral port for tests.
    pub listen_port: Option<u16>,
    pub handoff_addr: SocketAddr,
    pub dns_upstream: Option<SocketAddr>,
    pub max_peers: usize,
    pub max_tcp_connections: usize,
}

impl Default for WireGuardOptions {
    fn default() -> Self {
        Self {
            state_path: crate::platform::data_dir()
                .join("wireguard")
                .join("peers.json"),
            bind_ip: IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
            listen_port: None,
            handoff_addr: SocketAddr::from(([127, 0, 0, 1], 8089)),
            dns_upstream: Some(SocketAddr::from(([1, 1, 1, 1], 53))),
            max_peers: 128,
            max_tcp_connections: 64,
        }
    }
}

/// Real Rust-native WireGuard backend. It is opt-in and never selected by the
/// default CLI until MIN-26; no root, TUN, pf or external process is used.
pub struct WireGuardTransport {
    options: WireGuardOptions,
    handoff: Arc<dyn PeerHandoff>,
    runtime: Mutex<Option<crate::wireguard_runtime::WireGuardRuntime>>,
}

impl std::fmt::Debug for WireGuardTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WireGuardTransport")
            .field("options", &self.options)
            .field(
                "runtime_active",
                &self
                    .runtime
                    .lock()
                    .map(|guard| guard.is_some())
                    .unwrap_or(false),
            )
            .finish()
    }
}

impl Default for WireGuardTransport {
    fn default() -> Self {
        Self::new(WireGuardOptions::default())
    }
}

impl WireGuardTransport {
    pub fn new(options: WireGuardOptions) -> Self {
        let handoff = Arc::new(crate::wireguard_runtime::LocalTransparentHandoff::new(
            options.handoff_addr,
        ));
        Self::with_handoff(options, handoff)
    }

    pub fn with_handoff(options: WireGuardOptions, handoff: Arc<dyn PeerHandoff>) -> Self {
        Self {
            options,
            handoff,
            runtime: Mutex::new(None),
        }
    }

    pub fn runtime_status(&self) -> Option<crate::wireguard_runtime::WireGuardRuntimeStatus> {
        self.runtime
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|runtime| runtime.status()))
    }

    fn status_snapshot(
        status: &crate::wireguard_runtime::WireGuardRuntimeStatus,
    ) -> GatewaySnapshot {
        GatewaySnapshot {
            transport: TransportId::WireGuard,
            capabilities: TransportCapabilities::for_transport(TransportId::WireGuard),
            health: status.health,
            policy: status.policy,
            traffic: TrafficObservability::wireguard(status),
            peers: status
                .peers
                .iter()
                .map(|peer| peer.context.clone())
                .collect(),
            lifecycle: Some(GatewayLifecycleSnapshot {
                instance_id: status.instance_id.clone(),
                supervisor_pid: std::process::id(),
                child_pid: None,
                started_at: status.started_at_ms,
                last_heartbeat_at: status.last_heartbeat_at_ms,
                exit_code: None,
                exit_signal: None,
                exit_reason: status.last_error.clone(),
            }),
            recovery: GatewayRecoverySnapshot {
                status: if status.last_error.is_some() {
                    "degraded"
                } else {
                    "not_needed"
                }
                .into(),
                errors: status.last_error.iter().cloned().collect(),
            },
        }
    }
}

impl GatewayTransport for WireGuardTransport {
    fn id(&self) -> TransportId {
        TransportId::WireGuard
    }

    fn capabilities(&self) -> TransportCapabilities {
        TransportCapabilities::for_transport(TransportId::WireGuard)
    }

    fn preflight(&self, policy: &TrafficPolicy) -> Result<PreflightReport> {
        let capabilities = self.capabilities();
        if policy.block_quic && !capabilities.contains(Capability::SupportsBlockQuic) {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "block_quic toggle is unsupported for WireGuard; UDP/QUIC is always fail-closed blocked/uninspected in this release",
            ));
        }
        if gateway_run::singbox_active() {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "sing-box Gateway is already active; stop it before starting WireGuard",
            ));
        }
        if crate::wireguard_daemon::is_running() {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "WireGuard gateway is already running",
            ));
        }
        match crate::wireguard_runtime::preflight_state(&self.options.state_path) {
            Ok(()) => Ok(PreflightReport::ready(self.id(), capabilities)),
            Err(error) => Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                format!("{error:#}"),
            )),
        }
    }

    fn start(&self, policy: &TrafficPolicy) -> Result<TransportEvent> {
        let report = self.preflight(policy)?;
        if !report.ready {
            bail!("{}", report.issues.join("; "));
        }
        let mut guard = self
            .runtime
            .lock()
            .map_err(|_| anyhow::anyhow!("WireGuard runtime lock poisoned"))?;
        if guard.is_some() {
            bail!("WireGuard transport is already active for this Gateway instance");
        }
        let config = crate::wireguard_runtime::WireGuardRuntimeConfig {
            state_path: self.options.state_path.clone(),
            bind_ip: self.options.bind_ip,
            listen_port: self.options.listen_port,
            dns_upstream: self.options.dns_upstream,
            policy: *policy,
            max_peers: self.options.max_peers,
            max_tcp_connections: self.options.max_tcp_connections,
        };
        let runtime =
            crate::wireguard_runtime::WireGuardRuntime::start(config, self.handoff.clone())?;
        let instance_id = runtime.status().instance_id;
        *guard = Some(runtime);
        Ok(TransportEvent::Started {
            transport: TransportId::WireGuard,
            instance_id: if instance_id.is_empty() {
                None
            } else {
                Some(instance_id)
            },
        })
    }

    fn stop(&self) -> Result<TransportEvent> {
        if let Ok(mut guard) = self.runtime.lock() {
            if let Some(mut runtime) = guard.take() {
                runtime.stop();
            }
        }
        Ok(TransportEvent::Stopped {
            transport: TransportId::WireGuard,
        })
    }

    fn status(&self) -> Result<GatewayStatus> {
        let status = self.runtime_status();
        match status {
            Some(status) => Ok(GatewayStatus {
                transport: TransportId::WireGuard,
                health: status.health,
                snapshot: Some(Self::status_snapshot(&status)),
            }),
            None => Ok(GatewayStatus::stopped(TransportId::WireGuard)),
        }
    }

    fn snapshot(&self) -> Result<Option<GatewaySnapshot>> {
        Ok(self
            .runtime_status()
            .map(|status| Self::status_snapshot(&status)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn singbox_is_the_legacy_default_and_declares_its_capabilities() {
        assert_eq!(LEGACY_DEFAULT_TRANSPORT, TransportId::SingBox);
        let transport = SingBoxTransport::default();
        assert_eq!(transport.id(), TransportId::SingBox);
        assert_eq!(transport.options.tun, "utun6");
        let caps = transport.capabilities();
        for expected in [
            Capability::RequiresRoot,
            Capability::UsesTun,
            Capability::UsesPf,
            Capability::UsesLaunchd,
            Capability::RequiresExternalBinary,
            Capability::SupportsBlockQuic,
        ] {
            assert!(caps.contains(expected), "missing {expected:?}");
        }
        assert!(!caps.contains(Capability::SupportsTransportConfirmedIdentity));
        assert!(!caps.contains(Capability::SupportsUnprivileged));
        let object: &dyn GatewayTransport = &transport;
        assert_eq!(object.id(), TransportId::SingBox);
    }

    #[test]
    fn peer_contexts_keep_unknown_inferred_and_transport_confirmed_distinct() {
        let unknown = PeerContext::unknown(TransportId::SingBox);
        assert_eq!(unknown.identity, PeerIdentity::Unknown);
        assert_eq!(unknown.source_ip, None);
        assert_eq!(unknown.transport_peer_id, None);

        let inferred =
            PeerContext::inferred_source_ip(TransportId::SingBox, "192.0.2.10".parse().unwrap());
        assert_eq!(inferred.identity, PeerIdentity::InferredSourceIp);
        assert!(inferred.source_ip.is_some());
        assert_eq!(inferred.transport_peer_id, None);
        assert_eq!(inferred.tunnel_addr, None);

        let wg = PeerContext::wireguard_transport_confirmed(
            "peer-public-key",
            "fd00::2".parse().unwrap(),
        );
        assert_eq!(wg.transport, TransportId::WireGuard);
        assert_eq!(wg.identity, PeerIdentity::TransportConfirmed);
        assert_eq!(wg.transport_peer_id.as_deref(), Some("peer-public-key"));
        assert_eq!(wg.tunnel_addr, Some("fd00::2".parse().unwrap()));
        assert_eq!(wg.source_ip, None);
        let json = serde_json::to_string(&wg).unwrap();
        assert_eq!(serde_json::from_str::<PeerContext>(&json).unwrap(), wg);
    }

    #[test]
    fn singbox_peer_metadata_is_inferred_never_transport_confirmed() {
        let transport = SingBoxTransport::new(SingBoxOptions {
            client_ip: Some("192.0.2.20".into()),
            ..SingBoxOptions::default()
        });
        let peers = transport.peer_contexts();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].identity, PeerIdentity::InferredSourceIp);
        assert_eq!(peers[0].transport_peer_id, None);
        assert_eq!(peers[0].tunnel_addr, None);
    }

    #[derive(Debug)]
    struct FakeState {
        health: GatewayHealth,
        policy: TrafficPolicy,
        peers: Vec<PeerContext>,
        events: Vec<TransportEvent>,
        snapshot: Option<GatewaySnapshot>,
        fail_preflight: Option<String>,
        fail_start: Option<String>,
        active: bool,
    }

    struct FakeTransport {
        id: TransportId,
        capabilities: TransportCapabilities,
        inner: Mutex<FakeState>,
    }

    impl FakeTransport {
        fn new(id: TransportId, capabilities: TransportCapabilities) -> Self {
            Self {
                id,
                capabilities,
                inner: Mutex::new(FakeState {
                    health: GatewayHealth::Stopped,
                    policy: TrafficPolicy::default(),
                    peers: Vec::new(),
                    events: Vec::new(),
                    snapshot: None,
                    fail_preflight: None,
                    fail_start: None,
                    active: false,
                }),
            }
        }

        fn events(&self) -> Vec<TransportEvent> {
            self.inner.lock().unwrap().events.clone()
        }

        fn set_failure(&self, preflight: Option<&str>, start: Option<&str>) {
            let mut inner = self.inner.lock().unwrap();
            inner.fail_preflight = preflight.map(str::to_string);
            inner.fail_start = start.map(str::to_string);
        }
    }

    impl GatewayTransport for FakeTransport {
        fn id(&self) -> TransportId {
            self.id
        }

        fn capabilities(&self) -> TransportCapabilities {
            self.capabilities.clone()
        }

        fn preflight(&self, policy: &TrafficPolicy) -> Result<PreflightReport> {
            let inner = self.inner.lock().unwrap();
            if let Some(error) = &inner.fail_preflight {
                return Ok(PreflightReport::not_ready(
                    self.id,
                    self.capabilities.clone(),
                    error.clone(),
                ));
            }
            if policy.block_quic && !self.capabilities.contains(Capability::SupportsBlockQuic) {
                return Ok(PreflightReport::not_ready(
                    self.id,
                    self.capabilities.clone(),
                    "block_quic is not supported by this transport",
                ));
            }
            Ok(PreflightReport::ready(self.id, self.capabilities.clone()))
        }

        fn start(&self, policy: &TrafficPolicy) -> Result<TransportEvent> {
            let report = self.preflight(policy)?;
            if !report.ready {
                bail!("{}", report.issues.join("; "));
            }
            let mut inner = self.inner.lock().unwrap();
            if inner.active {
                bail!("a transport is already active for this Gateway instance");
            }
            if let Some(error) = &inner.fail_start {
                bail!("{error}");
            }
            inner.active = true;
            inner.health = GatewayHealth::Running;
            inner.policy = *policy;
            let event = TransportEvent::Started {
                transport: self.id,
                instance_id: Some("fake-instance".into()),
            };
            inner.events.push(event.clone());
            inner.snapshot = Some(GatewaySnapshot {
                transport: self.id,
                capabilities: self.capabilities.clone(),
                health: GatewayHealth::Running,
                policy: *policy,
                peers: inner.peers.clone(),
                lifecycle: Some(GatewayLifecycleSnapshot {
                    instance_id: "fake-instance".into(),
                    supervisor_pid: 1,
                    child_pid: None,
                    started_at: 0,
                    last_heartbeat_at: 0,
                    exit_code: None,
                    exit_signal: None,
                    exit_reason: None,
                }),
                traffic: TrafficObservability::singbox(policy.block_quic),
                recovery: GatewayRecoverySnapshot {
                    status: "not_needed".into(),
                    errors: Vec::new(),
                },
            });
            Ok(event)
        }

        fn stop(&self) -> Result<TransportEvent> {
            let mut inner = self.inner.lock().unwrap();
            let was_active = inner.active;
            inner.active = false;
            inner.health = GatewayHealth::Stopped;
            let event = TransportEvent::Stopped { transport: self.id };
            if was_active {
                inner.events.push(event.clone());
            }
            if let Some(snapshot) = inner.snapshot.as_mut() {
                snapshot.health = GatewayHealth::Stopped;
                snapshot.lifecycle = None;
            }
            Ok(event)
        }

        fn status(&self) -> Result<GatewayStatus> {
            let inner = self.inner.lock().unwrap();
            Ok(GatewayStatus {
                transport: self.id,
                health: inner.health,
                snapshot: inner.snapshot.clone(),
            })
        }

        fn snapshot(&self) -> Result<Option<GatewaySnapshot>> {
            Ok(self.inner.lock().unwrap().snapshot.clone())
        }
    }

    #[test]
    fn fake_transport_lifecycle_capabilities_and_snapshot() {
        let transport = FakeTransport::new(
            TransportId::SingBox,
            TransportCapabilities::new([Capability::SupportsBlockQuic]),
        );
        let policy = TrafficPolicy::new(true);
        assert!(transport.preflight(&policy).unwrap().ready);
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);

        let started = transport.start(&policy).unwrap();
        assert_eq!(started.transport(), TransportId::SingBox);
        assert!(matches!(
            started,
            TransportEvent::Started {
                instance_id: Some(_),
                ..
            }
        ));
        assert!(
            transport.start(&policy).is_err(),
            "only one active transport is allowed"
        );

        let status = transport.status().unwrap();
        assert_eq!(status.health, GatewayHealth::Running);
        let snapshot = transport.snapshot().unwrap().unwrap();
        assert_eq!(snapshot.transport, TransportId::SingBox);
        assert_eq!(snapshot.health, GatewayHealth::Running);
        assert_eq!(snapshot.policy, policy);
        assert!(snapshot
            .capabilities
            .contains(Capability::SupportsBlockQuic));
        assert!(snapshot.lifecycle.is_some());
        assert_eq!(snapshot.recovery.status, "not_needed");

        let stopped = transport.stop().unwrap();
        assert_eq!(
            stopped,
            TransportEvent::Stopped {
                transport: TransportId::SingBox
            }
        );
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
        assert_eq!(
            transport.snapshot().unwrap().unwrap().health,
            GatewayHealth::Stopped
        );
        assert!(transport.stop().is_ok(), "stop is idempotent");
        assert_eq!(
            transport.events(),
            vec![
                started,
                TransportEvent::Stopped {
                    transport: TransportId::SingBox
                }
            ]
        );
    }

    #[test]
    fn fake_transport_reports_capability_preflight_failure_without_activating() {
        let transport = FakeTransport::new(TransportId::SingBox, TransportCapabilities::default());
        let report = transport.preflight(&TrafficPolicy::new(true)).unwrap();
        assert!(!report.ready);
        assert!(report
            .issues
            .iter()
            .any(|issue| issue.contains("block_quic")));

        let error = transport.start(&TrafficPolicy::new(true)).unwrap_err();
        assert!(format!("{error:#}").contains("block_quic"));
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
        assert!(transport.snapshot().unwrap().is_none());
        assert!(transport.events().is_empty());
    }

    #[test]
    fn fake_transport_surfaces_preflight_and_start_errors() {
        let transport = FakeTransport::new(
            TransportId::SingBox,
            TransportCapabilities::new([Capability::SupportsBlockQuic]),
        );
        transport.set_failure(Some("preflight denied"), Some("spawn failed"));
        let report = transport.preflight(&TrafficPolicy::default()).unwrap();
        assert!(!report.ready);
        assert_eq!(report.issues, vec!["preflight denied".to_string()]);
        let error = transport.start(&TrafficPolicy::default()).unwrap_err();
        assert!(format!("{error:#}").contains("preflight denied"));
        transport.set_failure(None, Some("spawn failed"));
        let error = transport.start(&TrafficPolicy::default()).unwrap_err();
        assert!(format!("{error:#}").contains("spawn failed"));
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
        assert!(transport.events().is_empty());
    }

    #[test]
    fn wireguard_transport_is_opt_in_and_does_not_claim_block_quic() {
        let transport = WireGuardTransport::default();
        assert_eq!(transport.id(), TransportId::WireGuard);
        assert!(transport
            .capabilities()
            .contains(Capability::SupportsUnprivileged));
        assert!(transport
            .capabilities()
            .contains(Capability::SupportsTransportConfirmedIdentity));
        assert!(!transport.capabilities().contains(Capability::RequiresRoot));
        assert!(!transport.capabilities().contains(Capability::UsesTun));
        assert!(!transport.capabilities().contains(Capability::UsesPf));
        assert!(!transport
            .capabilities()
            .contains(Capability::SupportsBlockQuic));
        let report = transport.preflight(&TrafficPolicy::new(true)).unwrap();
        assert!(!report.ready);
        assert!(report.issues.iter().any(|issue| {
            issue.contains("block_quic")
                && issue.contains("blocked/uninspected")
                && !issue.contains("direct")
        }));
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
        assert!(transport.snapshot().unwrap().is_none());
        assert!(transport.stop().is_ok(), "stop is idempotent before start");
        assert_ne!(LEGACY_DEFAULT_TRANSPORT, TransportId::WireGuard);
    }

    #[test]
    fn handoff_peer_context_converts_without_losing_identity_confidence() {
        use crate::gateway_handoff::{HandoffPeer, HandoffSigner};
        let signer =
            HandoffSigner::generate_instance_lifetime("transport-test", 1, "test-net").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let unknown: PeerContext = signer
            .issue_verified(HandoffPeer::Unknown, now)
            .unwrap()
            .peer_context()
            .into();
        assert_eq!(unknown.transport, TransportId::SingBox);
        assert_eq!(unknown.identity, PeerIdentity::Unknown);
        assert_eq!(unknown.source_ip, None);

        let inferred: PeerContext = signer
            .issue_verified(
                HandoffPeer::tun_source_ip("192.168.3.190".parse().unwrap(), Some("Pixel".into())),
                now,
            )
            .unwrap()
            .peer_context()
            .into();
        assert_eq!(inferred.identity, PeerIdentity::InferredSourceIp);
        assert_eq!(inferred.source_ip, Some("192.168.3.190".parse().unwrap()));
        assert_eq!(inferred.display_name.as_deref(), Some("Pixel"));

        let confirmed: PeerContext = signer
            .issue_verified(
                HandoffPeer::wireguard_peer(
                    "wg-public-key",
                    "10.7.0.2".parse().unwrap(),
                    Some("WG Phone".into()),
                ),
                now,
            )
            .unwrap()
            .peer_context()
            .into();
        assert_eq!(confirmed.transport, TransportId::WireGuard);
        assert_eq!(confirmed.identity, PeerIdentity::TransportConfirmed);
        assert_eq!(
            confirmed.transport_peer_id.as_deref(),
            Some("wg-public-key")
        );
        assert_eq!(confirmed.tunnel_addr, Some("10.7.0.2".parse().unwrap()));
        assert_eq!(confirmed.source_ip, None);
        assert_eq!(confirmed.display_name.as_deref(), Some("WG Phone"));
    }

    #[test]
    fn singbox_traffic_policy_reports_direct_or_blocked_and_unknown_counters() {
        let direct = TrafficObservability::singbox(false);
        assert_eq!(direct.policy.http.handling, TrafficHandling::Captured);
        assert_eq!(direct.policy.http.inspection, TrafficInspection::Inspected);
        assert_eq!(direct.policy.https.handling, TrafficHandling::Captured);
        assert_eq!(direct.policy.dns.handling, TrafficHandling::Direct);
        assert_eq!(direct.policy.dns.inspection, TrafficInspection::Uninspected);
        assert_eq!(direct.policy.udp.handling, TrafficHandling::Direct);
        assert_eq!(direct.policy.quic.handling, TrafficHandling::Direct);
        assert_eq!(
            direct.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(direct.policy.ipv6.handling, TrafficHandling::Unsupported);
        assert_eq!(direct.counters, TrafficCounters::default());
        assert_eq!(direct.counters.http_captured, None);
        assert_eq!(direct.counters.udp_blocked, None);
        assert_eq!(direct.counters.quic_blocked, None);
        assert_eq!(direct.counters_status, TrafficCountersStatus::Unknown);
        assert_eq!(direct.updated_at_ms, None);
        assert!(direct.counters_summary().contains("http_captured=unknown"));
        assert!(direct.counters_summary().contains("status=unknown"));

        let blocked = TrafficObservability::singbox(true);
        assert_eq!(blocked.policy.quic.handling, TrafficHandling::Blocked);
        assert_eq!(
            blocked.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_ne!(blocked.policy.quic.handling, TrafficHandling::Direct);
        assert_eq!(blocked.policy.udp.handling, TrafficHandling::Direct);
        assert_eq!(blocked.counters, TrafficCounters::default());
        assert_eq!(blocked.counters_status, TrafficCountersStatus::Unknown);
        assert!(blocked
            .policy_summary()
            .contains("quic=blocked/uninspected"));
        assert!(!blocked.policy_summary().contains("dns=captured"));
    }

    #[test]
    fn wireguard_policy_is_explicitly_fail_closed_and_never_direct_udp() {
        let policy = TransportTrafficPolicy::wireguard();
        assert_eq!(policy.http, TrafficPathPolicy::captured());
        assert_eq!(policy.https, TrafficPathPolicy::captured());
        assert_eq!(policy.dns, TrafficPathPolicy::relay());
        assert_eq!(policy.udp, TrafficPathPolicy::blocked());
        assert_eq!(policy.quic, TrafficPathPolicy::blocked());
        assert_eq!(policy.ipv6, TrafficPathPolicy::blocked());
        assert_eq!(policy.udp.inspection, TrafficInspection::Uninspected);
        assert_eq!(policy.quic.inspection, TrafficInspection::Uninspected);
        assert_eq!(policy.dns.inspection, TrafficInspection::Uninspected);
        assert_ne!(policy.dns.handling, TrafficHandling::Direct);
        assert_ne!(policy.udp.handling, TrafficHandling::Direct);
        assert_ne!(policy.quic.handling, TrafficHandling::Direct);
        assert!(policy.summary().contains("quic=blocked/uninspected"));
        assert!(policy.summary().contains("dns=relay/uninspected"));
    }

    #[test]
    fn default_traffic_observability_claims_nothing() {
        let unknown = TrafficObservability::default();
        assert_eq!(unknown.policy, TransportTrafficPolicy::unknown());
        assert_eq!(unknown.counters, TrafficCounters::default());
        assert_eq!(unknown.counters_status, TrafficCountersStatus::Unknown);
        assert_eq!(unknown.updated_at_ms, None);
        assert!(!unknown.policy_summary().contains("direct"));
        assert!(unknown.policy_summary().contains("unknown/unknown"));
    }
}
