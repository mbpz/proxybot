//! Transport-neutral Gateway boundary and its two explicit backends.
//!
//! [`SingBoxTransport`] is the **Beta compatibility** backend (root, TUN/pf,
//! launchd and a separately installed GPL-3.0 sing-box binary; ProxyBot does
//! not bundle it). [`WireGuardTransport`] is the Rust-native **Release
//! Candidate opt-in** backend (no root/TUN/pf/sing-box). `gateway start` selects
//! SingBox only as the legacy default until the MIN-26 GA decision; WireGuard
//! requires an explicit `--transport wireguard`. No default switch is made here.
//!
//! Both backends arbitrate the single Gateway instance through the
//! engine-owned [`crate::gateway::lease`]: preflight state-file checks are
//! advisory diagnostics, while `start` must acquire the host-wide durable
//! lease atomically before doing any work, so two backends can never run in
//! parallel for the same instance even under concurrent start requests.

use crate::gateway::launchd;
use crate::gateway::lease;
use crate::gateway::run as gateway_run;
use crate::gateway::singbox_config;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[allow(unused_imports)]
pub use proxybot_core::{
    Capability, GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
    GatewayStatus, PeerContext, PeerIdentity, PreflightReport, TrafficCounters,
    TrafficCountersStatus, TrafficHandling, TrafficInspection, TrafficObservability,
    TrafficPathPolicy, TrafficPolicy, TransportCapabilities, TransportId, TransportMaturity,
    TransportTrafficPolicy,
};

/// Turn a non-free lease observation into a typed preflight issue. An
/// `Unavailable` probe is never treated as free.
fn lease_conflict_issue(selected: TransportId, status: lease::LeaseStatus) -> Option<String> {
    match status {
        lease::LeaseStatus::Free => None,
        lease::LeaseStatus::Held { record } => Some(match record {
            Some(record) => format!(
                "gateway backend lease is held by {} (owner {}, pid {}); stop it before starting {}",
                record.backend.display_label(),
                record.owner,
                record.pid,
                selected.display_label()
            ),
            None => format!(
                "gateway backend lease is held by another owner; stop the active Gateway before starting {}",
                selected.display_label()
            ),
        }),
        lease::LeaseStatus::Unavailable { reason } => Some(format!(
            "cannot verify Gateway backend exclusivity before starting {}: {reason}",
            selected.display_label()
        )),
    }
}

/// Current legacy default until the MIN-26 GA decision. It is explicitly
/// `SingBox` Beta compatibility; MIN-29 does not flip it to WireGuard. Only
/// explicit `--transport wireguard` selects the Release Candidate opt-in.
#[allow(dead_code)]
pub const LEGACY_DEFAULT_TRANSPORT: TransportId = TransportId::SingBox;

/// Convert the authenticated handoff's peer context into the shared core
/// transport-neutral `PeerContext` in one direction at the Lite boundary.
#[allow(dead_code)]
pub(crate) fn peer_context_from_handoff(
    context: crate::gateway::handoff::PeerContext,
) -> PeerContext {
    let transport = match context.transport {
        crate::gateway::handoff::HandoffTransport::SingBox => TransportId::SingBox,
        crate::gateway::handoff::HandoffTransport::WireGuard => TransportId::WireGuard,
    };
    let identity = match context.identity {
        crate::gateway::handoff::PeerIdentity::Unknown => PeerIdentity::Unknown,
        crate::gateway::handoff::PeerIdentity::InferredSourceIp => PeerIdentity::InferredSourceIp,
        crate::gateway::handoff::PeerIdentity::TransportConfirmed => {
            PeerIdentity::TransportConfirmed
        }
    };
    PeerContext {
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
/// active for an instance: preflight state checks are advisory diagnostics,
/// while `start` must acquire the engine-owned host-wide durable
/// `gateway::lease` before doing any work. The lease is held for the running
/// owner's lifetime and released on stop/drop, so concurrent starts across
/// threads/processes grant at most one backend.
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
    /// `None` auto-selects a free utun (prefers `utun6`); an explicit name
    /// that already exists is rejected instead of reused.
    pub tun: Option<String>,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
    /// Host/sidecar executable implementing `gateway supervise`/`service`.
    /// Hosts must inject the current CLI executable or their bound sidecar
    /// (the engine never calls `current_exe`). Empty rejects start/install.
    pub host_program: PathBuf,
}

impl Default for SingBoxOptions {
    fn default() -> Self {
        Self {
            singbox: None,
            tun: None,
            client_ip: None,
            devices: None,
            host_program: PathBuf::new(),
        }
    }
}

/// Explicit adapter for the existing sing-box + TUN + pf + launchd path.
///
/// This is the **Beta compatibility** backend: root, TUN/pf, launchd and an
/// external GPL-3.0 sing-box binary (not bundled). It is the legacy default
/// only until MIN-26; it starts only when explicitly selected (or selected by
/// the unchanged legacy default) and never in parallel with WireGuard.
#[derive(Debug, Clone, Default)]
pub struct SingBoxTransport {
    options: SingBoxOptions,
}

impl SingBoxTransport {
    pub fn new(options: SingBoxOptions) -> Self {
        Self { options }
    }

    /// Typed status report for hosts that want the CLI-formatted projection
    /// data without engine-side printing.
    pub fn status_report(&self) -> Result<gateway_run::GatewayStatusReport> {
        let _ = self.status()?;
        gateway_run::status()
    }

    pub fn install_service(
        &self,
        args: launchd::InstallServiceOptions,
    ) -> Result<launchd::LaunchdInstallOutcome> {
        launchd::install(&self.options.host_program, args)
    }

    pub fn uninstall_service(&self) -> Result<launchd::LaunchdUninstallOutcome> {
        launchd::uninstall()
    }

    /// Start the sing-box backend and return both the transport event and the
    /// typed supervisor outcome (warnings/instance/log details) for host
    /// formatting. Requires `SingBoxOptions::host_program` to be injected.
    pub fn start_with_outcome(
        &self,
        policy: &TrafficPolicy,
    ) -> Result<(TransportEvent, gateway_run::GatewayStartOutcome)> {
        if self.options.host_program.as_os_str().is_empty() {
            bail!("gateway host program path is required (inject CLI sidecar executable)");
        }
        if crate::gateway::wireguard_daemon::is_running() {
            bail!(
                "WireGuard gateway (Release Candidate, opt-in) is already running; stop it before starting SingBox (Beta compatibility)"
            );
        }
        // `gateway_run::start` remains authoritative: it owns the start lock,
        // stale-state reconciliation and recovery ordering. Calling the
        // side-effect-free preflight first would incorrectly reject a start
        // that must first report or reconcile a failed previous instance.
        let outcome = gateway_run::start(self.start_options(policy))?;
        let instance_id = outcome.instance_id().map(str::to_string);
        Ok((
            TransportEvent::Started {
                transport: self.id(),
                instance_id,
            },
            outcome,
        ))
    }

    /// The exact engine start inputs the transport forwards: block_quic and
    /// the `--devices` file come from the selected policy / backend options,
    /// never from a default. `gateway_run::start` then passes them to the
    /// supervisor that writes the real sing-box config.
    fn start_options(&self, policy: &TrafficPolicy) -> gateway_run::StartOptions {
        gateway_run::StartOptions {
            host_program: self.options.host_program.clone(),
            block_quic: policy.block_quic,
            singbox: self.options.singbox.clone(),
            tun: self.options.tun.clone(),
            client_ip: self.options.client_ip.clone(),
            devices: self.options.devices.clone(),
        }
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
        if let Some(issue) = lease_conflict_issue(self.id(), lease::probe()) {
            return Ok(PreflightReport::not_ready(self.id(), capabilities, issue));
        }
        match gateway_run::preflight_singbox(self.options.singbox.as_deref()) {
            Ok(()) if crate::gateway::wireguard_daemon::is_running() => {
                Ok(PreflightReport::not_ready(
                    self.id(),
                    capabilities,
                    "WireGuard gateway (Release Candidate, opt-in) is already running; stop it before starting SingBox (Beta compatibility)",
                ))
            }
            Ok(()) => Ok(PreflightReport::ready(self.id(), capabilities)),
            Err(error) => Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                format!("{error:#}"),
            )),
        }
    }

    fn start(&self, policy: &TrafficPolicy) -> Result<TransportEvent> {
        Ok(self.start_with_outcome(policy)?.0)
    }

    fn stop(&self) -> Result<TransportEvent> {
        let _ = gateway_run::stop()?;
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

/// Real Rust-native WireGuard backend. It is the Release Candidate opt-in
/// backend and is never selected by the default CLI until MIN-26; no root,
/// TUN, pf or external process is used.
pub struct WireGuardTransport {
    options: WireGuardOptions,
    handoff: Arc<dyn PeerHandoff>,
    runtime: Mutex<Option<ActiveWireGuardRuntime>>,
}

/// A live WireGuard runtime plus the engine-owned host-wide backend lease it
/// holds until `stop`/drop.
struct ActiveWireGuardRuntime {
    runtime: crate::gateway::wireguard_runtime::WireGuardRuntime,
    _lease: lease::LeaseGuard,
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
        let handoff = Arc::new(
            crate::gateway::wireguard_runtime::LocalTransparentHandoff::new(options.handoff_addr),
        );
        Self::with_handoff(options, handoff)
    }

    pub fn with_handoff(options: WireGuardOptions, handoff: Arc<dyn PeerHandoff>) -> Self {
        Self {
            options,
            handoff,
            runtime: Mutex::new(None),
        }
    }

    pub fn runtime_status(
        &self,
    ) -> Option<crate::gateway::wireguard_runtime::WireGuardRuntimeStatus> {
        self.runtime
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.runtime.status()))
    }

    fn status_snapshot(
        status: &crate::gateway::wireguard_runtime::WireGuardRuntimeStatus,
    ) -> GatewaySnapshot {
        GatewaySnapshot {
            transport: TransportId::WireGuard,
            capabilities: TransportCapabilities::for_transport(TransportId::WireGuard),
            health: status.health,
            policy: status.policy,
            traffic: status.traffic_observability(),
            flow_evidence: proxybot_core::FlowEvidenceSummary::from_snapshot(&status.flow_evidence),
            flow_capture_error: None,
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
        if let Some(issue) = lease_conflict_issue(self.id(), lease::probe()) {
            return Ok(PreflightReport::not_ready(self.id(), capabilities, issue));
        }
        if gateway_run::singbox_active() {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "SingBox Gateway (Beta compatibility) is already active; stop it before starting WireGuard (Release Candidate, opt-in)",
            ));
        }
        if crate::gateway::wireguard_daemon::is_running() {
            return Ok(PreflightReport::not_ready(
                self.id(),
                capabilities,
                "WireGuard gateway is already running",
            ));
        }
        match crate::gateway::wireguard_runtime::preflight_state(&self.options.state_path) {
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
        // Authoritative exclusion: the atomic non-blocking `flock` succeeds for
        // at most one backend owner across threads and processes. The state
        // checks in `preflight` are advisory only and may race.
        let lease_guard = lease::try_acquire(lease::LeaseRecord::new(
            TransportId::WireGuard,
            "wireguard-transport",
        ))
        .map_err(|error| anyhow::anyhow!("{error}"))?;
        let config = crate::gateway::wireguard_runtime::WireGuardRuntimeConfig {
            state_path: self.options.state_path.clone(),
            bind_ip: self.options.bind_ip,
            listen_port: self.options.listen_port,
            dns_upstream: self.options.dns_upstream,
            policy: *policy,
            max_peers: self.options.max_peers,
            max_tcp_connections: self.options.max_tcp_connections,
        };
        let runtime = crate::gateway::wireguard_runtime::WireGuardRuntime::start(
            config,
            self.handoff.clone(),
        )?;
        let instance_id = runtime.status().instance_id;
        *guard = Some(ActiveWireGuardRuntime {
            runtime,
            _lease: lease_guard,
        });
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
            if let Some(active) = guard.take() {
                let ActiveWireGuardRuntime {
                    mut runtime,
                    _lease,
                } = active;
                runtime.stop();
                // `_lease` drops after the runtime has stopped, so a new
                // backend cannot acquire the lease while the UDP port is
                // still bound.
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
        assert_eq!(transport.options.tun, None);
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
        assert_eq!(
            TransportId::SingBox.maturity(),
            TransportMaturity::BetaCompatibility
        );
        assert_eq!(
            TransportId::SingBox.display_label(),
            "SingBox (Beta compatibility)"
        );
        assert_eq!(
            TransportId::WireGuard.maturity(),
            TransportMaturity::ReleaseCandidateOptIn
        );
        assert_eq!(
            TransportId::WireGuard.display_label(),
            "WireGuard (Release Candidate, opt-in)"
        );
        // MIN-29 does not flip the legacy default; MIN-26 owns the GA decision.
        assert_eq!(LEGACY_DEFAULT_TRANSPORT, TransportId::SingBox);
        assert_ne!(LEGACY_DEFAULT_TRANSPORT, TransportId::WireGuard);
    }

    #[test]
    fn lease_held_by_wireguard_blocks_singbox_preflight() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let guard = lease::try_acquire(lease::LeaseRecord::new(
            TransportId::WireGuard,
            "min29-test-wireguard",
        ))
        .expect("test lease");
        let report = SingBoxTransport::default()
            .preflight(&TrafficPolicy::default())
            .unwrap();
        assert!(!report.ready);
        let issues = report.issues.join("; ");
        assert!(
            issues.contains("gateway backend lease is held by"),
            "{issues}"
        );
        assert!(
            issues.contains("WireGuard (Release Candidate, opt-in)"),
            "{issues}"
        );
        assert!(issues.contains("SingBox (Beta compatibility)"), "{issues}");
        drop(guard);
    }

    #[test]
    fn lease_held_by_singbox_blocks_wireguard_preflight_and_start() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let guard = lease::try_acquire(lease::LeaseRecord::new(
            TransportId::SingBox,
            "min29-test-singbox",
        ))
        .expect("test lease");
        let transport = WireGuardTransport::default();
        let report = transport.preflight(&TrafficPolicy::default()).unwrap();
        assert!(!report.ready);
        let issues = report.issues.join("; ");
        assert!(
            issues.contains("gateway backend lease is held by"),
            "{issues}"
        );
        assert!(issues.contains("SingBox (Beta compatibility)"), "{issues}");
        assert!(
            issues.contains("WireGuard (Release Candidate, opt-in)"),
            "{issues}"
        );
        let error = transport.start(&TrafficPolicy::default()).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("gateway backend lease is held by"),
            "{message}"
        );
        assert_eq!(transport.status().unwrap().health, GatewayHealth::Stopped);
        assert!(transport.snapshot().unwrap().is_none());
        drop(guard);
    }

    #[test]
    fn lease_probe_unavailable_is_a_preflight_failure_not_success() {
        // This test only exercises the typed message helper with an
        // Unavailable observation; it must never be treated as Free.
        let issue = lease_conflict_issue(
            TransportId::WireGuard,
            lease::LeaseStatus::Unavailable {
                reason: "permission denied".into(),
            },
        )
        .expect("unavailable lease must produce an issue");
        assert!(issue.contains("cannot verify Gateway backend exclusivity"));
        assert!(issue.contains("permission denied"));
        assert!(lease_conflict_issue(TransportId::SingBox, lease::LeaseStatus::Free).is_none());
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

    #[test]
    fn singbox_transport_forwards_block_quic_and_devices_into_engine_start_options() {
        let devices = PathBuf::from("/tmp/min99-profile/rules/gateway-devices.json");
        let transport = SingBoxTransport::new(SingBoxOptions {
            singbox: Some(PathBuf::from("/opt/homebrew/bin/sing-box")),
            tun: Some("utun9".into()),
            client_ip: Some("192.168.3.190".into()),
            devices: Some(devices.clone()),
            host_program: PathBuf::from("/opt/proxybot/bin/proxybot-sidecar"),
        });
        let enabled = transport.start_options(&TrafficPolicy::new(true));
        assert!(enabled.block_quic);
        assert_eq!(enabled.devices, Some(devices.clone()));
        assert_eq!(enabled.tun.as_deref(), Some("utun9"));
        assert_eq!(enabled.client_ip.as_deref(), Some("192.168.3.190"));
        assert_eq!(
            enabled.host_program,
            PathBuf::from("/opt/proxybot/bin/proxybot-sidecar")
        );
        assert_eq!(
            enabled.singbox,
            Some(PathBuf::from("/opt/homebrew/bin/sing-box"))
        );

        let disabled = transport.start_options(&TrafficPolicy::new(false));
        assert!(!disabled.block_quic);
        assert_eq!(disabled.devices, Some(devices));

        let defaults = SingBoxTransport::default().start_options(&TrafficPolicy::default());
        assert!(!defaults.block_quic);
        assert_eq!(defaults.devices, None);
        assert!(defaults.host_program.as_os_str().is_empty());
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
                flow_evidence: proxybot_core::FlowEvidenceSummary::default(),
                flow_capture_error: None,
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
        use crate::gateway::handoff::{HandoffPeer, HandoffSigner};
        let signer =
            HandoffSigner::generate_instance_lifetime("transport-test", 1, "test-net").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let unknown: PeerContext = peer_context_from_handoff(
            signer
                .issue_verified(HandoffPeer::Unknown, now)
                .unwrap()
                .peer_context(),
        );
        assert_eq!(unknown.transport, TransportId::SingBox);
        assert_eq!(unknown.identity, PeerIdentity::Unknown);
        assert_eq!(unknown.source_ip, None);

        let inferred: PeerContext = peer_context_from_handoff(
            signer
                .issue_verified(
                    HandoffPeer::tun_source_ip(
                        "192.168.3.190".parse().unwrap(),
                        Some("Pixel".into()),
                    ),
                    now,
                )
                .unwrap()
                .peer_context(),
        );
        assert_eq!(inferred.identity, PeerIdentity::InferredSourceIp);
        assert_eq!(inferred.source_ip, Some("192.168.3.190".parse().unwrap()));
        assert_eq!(inferred.display_name.as_deref(), Some("Pixel"));

        let confirmed: PeerContext = peer_context_from_handoff(
            signer
                .issue_verified(
                    HandoffPeer::wireguard_peer(
                        "wg-public-key",
                        "10.7.0.2".parse().unwrap(),
                        Some("WG Phone".into()),
                    ),
                    now,
                )
                .unwrap()
                .peer_context(),
        );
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
        assert_eq!(direct.policy.ipv6.handling, TrafficHandling::Unknown);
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
