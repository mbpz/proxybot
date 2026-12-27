//! Read-only Gateway status contract for the embedded local web UI.
//!
//! The web UI must show honest transport state, endpoint, peer handshake/RX/TX
//! stats, explicit traffic policy, real counters and freshness without
//! depending on root CLI output parsing. This module is platform-neutral at
//! the API boundary; macOS collects status from the native WireGuard daemon
//! state and the sing-box supervisor state. Other platforms report Gateway
//! unsupported while the explicit HTTP proxy UI remains available.

use serde::{Deserialize, Serialize};
use std::path::Path;

pub const PEER_ONLINE_WINDOW_MS: i64 = 180_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayPathPolicyView {
    pub handling: String,
    pub inspection: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayTrafficPolicyView {
    pub http: GatewayPathPolicyView,
    pub https: GatewayPathPolicyView,
    pub dns: GatewayPathPolicyView,
    pub udp: GatewayPathPolicyView,
    pub quic: GatewayPathPolicyView,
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
    /// last handshake is within `peer_online_window_ms`. This is a freshness
    /// heuristic, not proof of an active flow.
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
    /// `wireguard_daemon`, `singbox_supervisor`, `none`, or `unsupported`.
    pub source: String,
    pub transport: Option<String>,
    pub health: String,
    pub listen_endpoint: Option<String>,
    pub requested_policy: GatewayRequestedPolicyView,
    pub traffic: Option<GatewayTrafficView>,
    pub peers: Vec<GatewayPeerView>,
    pub lifecycle: Option<GatewayLifecycleView>,
    pub recovery: GatewayRecoveryView,
    pub state_updated_at_ms: Option<i64>,
    pub timeline: Vec<GatewayTimelineEntry>,
    pub error: Option<String>,
    pub peer_online_window_ms: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn empty_status(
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
        peers: Vec::new(),
        lifecycle: None,
        recovery: GatewayRecoveryView::default(),
        state_updated_at_ms: None,
        timeline: Vec::new(),
        error,
        peer_online_window_ms: PEER_ONLINE_WINDOW_MS,
    }
}

/// Current Gateway view for the UI. On non-macOS hosts Gateway is unsupported;
/// the explicit HTTP proxy UI remains fully available.
pub fn current_status(data_dir: &Path) -> GatewayUiStatus {
    #[cfg(target_os = "macos")]
    {
        inner::current_status(data_dir)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = data_dir;
        empty_status(
            false,
            "unsupported",
            "unsupported",
            Some("Gateway is supported on macOS only; explicit HTTP proxy mode is available on this platform.".into()),
        )
    }
}

#[cfg(target_os = "macos")]
mod inner {
    use super::*;
    use crate::gateway_run;
    use crate::gateway_transport::{
        GatewayHealth, GatewayRecoverySnapshot, GatewaySnapshot, PeerContext,
        TrafficCountersStatus, TrafficObservability, TransportId,
    };
    use crate::wireguard_daemon::{web_state, DaemonState};

    pub(super) fn current_status(data_dir: &Path) -> GatewayUiStatus {
        let now = now_ms();
        let wg = web_state(data_dir);
        let sb = gateway_run::web_status();
        if let Some((record, true)) = wg.as_ref() {
            return wireguard_status_from_record(record, true, now);
        }
        let sb_active = sb.as_ref().is_some_and(|status| {
            matches!(
                status.status.health,
                GatewayHealth::Running | GatewayHealth::Starting | GatewayHealth::Stopping
            )
        });
        if sb_active {
            if let Some(status) = sb {
                return singbox_status_from_web(status, now);
            }
        }
        if let Some((record, false)) = wg.as_ref() {
            return wireguard_status_from_record(record, false, now);
        }
        if let Some(status) = sb {
            return singbox_status_from_web(status, now);
        }
        empty_status(true, "none", "stopped", None)
    }

    fn path_view(policy: crate::gateway_transport::TrafficPathPolicy) -> GatewayPathPolicyView {
        GatewayPathPolicyView {
            handling: policy.handling.as_str().into(),
            inspection: policy.inspection.as_str().into(),
        }
    }

    fn policy_view(
        policy: &crate::gateway_transport::TransportTrafficPolicy,
    ) -> GatewayTrafficPolicyView {
        GatewayTrafficPolicyView {
            http: path_view(policy.http),
            https: path_view(policy.https),
            dns: path_view(policy.dns),
            udp: path_view(policy.udp),
            quic: path_view(policy.quic),
            ipv6: path_view(policy.ipv6),
        }
    }

    fn counters_view(counters: &crate::gateway_transport::TrafficCounters) -> GatewayCountersView {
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

    fn traffic_view(traffic: &TrafficObservability) -> GatewayTrafficView {
        GatewayTrafficView {
            policy: policy_view(&traffic.policy),
            counters: counters_view(&traffic.counters),
            counters_status: traffic.counters_status.as_str().into(),
            updated_at_ms: traffic.updated_at_ms,
        }
    }

    fn peer_view(
        peer: &PeerContext,
        alive: bool,
        health: GatewayHealth,
        now_ms: i64,
    ) -> GatewayPeerView {
        let online = alive
            && health == GatewayHealth::Running
            && peer
                .last_handshake_at_ms
                .is_some_and(|at| now_ms.saturating_sub(at) <= PEER_ONLINE_WINDOW_MS);
        GatewayPeerView {
            transport: match peer.transport {
                TransportId::WireGuard => "wireguard".into(),
                TransportId::SingBox => "singbox".into(),
            },
            identity: peer.identity.as_str().into(),
            transport_peer_id: peer.transport_peer_id.clone(),
            tunnel_addr: peer.tunnel_addr.map(|ip| ip.to_string()),
            source_ip: peer.source_ip.map(|ip| ip.to_string()),
            display_name: peer.display_name.clone(),
            last_handshake_at_ms: peer.last_handshake_at_ms,
            rx_bytes: peer.rx_bytes,
            tx_bytes: peer.tx_bytes,
            last_error: peer.last_error.clone(),
            online,
        }
    }

    fn peer_label(peer: &GatewayPeerView) -> String {
        if let Some(name) = peer.display_name.as_deref().filter(|name| !name.is_empty()) {
            return name.to_string();
        }
        if let Some(tunnel) = peer.tunnel_addr.as_deref() {
            return format!("peer {}", tunnel);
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

    pub(super) fn from_snapshot(
        source: &str,
        snapshot: &GatewaySnapshot,
        listen_endpoint: Option<String>,
        state_updated_at_ms: Option<i64>,
        error: Option<String>,
        now_ms: i64,
        alive: bool,
    ) -> GatewayUiStatus {
        let health = snapshot.health;
        let traffic = traffic_view(&snapshot.traffic);
        let peers: Vec<GatewayPeerView> = snapshot
            .peers
            .iter()
            .map(|peer| peer_view(peer, alive, health, now_ms))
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
            transport: Some(match snapshot.transport {
                TransportId::WireGuard => "wireguard".into(),
                TransportId::SingBox => "singbox".into(),
            }),
            health: health.as_str().into(),
            listen_endpoint,
            requested_policy: GatewayRequestedPolicyView {
                block_quic: snapshot.policy.block_quic,
            },
            traffic: Some(traffic),
            peers,
            lifecycle,
            recovery,
            state_updated_at_ms,
            timeline,
            error,
            peer_online_window_ms: PEER_ONLINE_WINDOW_MS,
        }
    }

    pub(super) fn wireguard_status_from_record(
        record: &DaemonState,
        alive: bool,
        now_ms: i64,
    ) -> GatewayUiStatus {
        let health = if alive {
            GatewayHealth::from_persisted_state(&record.health)
        } else {
            GatewayHealth::Stale
        };
        let mut traffic = record.traffic.clone();
        if traffic.counters_status == TrafficCountersStatus::Live
            && (!alive || health != GatewayHealth::Running)
        {
            traffic.counters_status = TrafficCountersStatus::Stale;
        }
        let lifecycle = crate::gateway_transport::GatewayLifecycleSnapshot {
            instance_id: record.instance_id.clone(),
            supervisor_pid: record.pid,
            child_pid: None,
            started_at: record.started_at_ms,
            last_heartbeat_at: record.updated_at_ms,
            exit_code: None,
            exit_signal: None,
            exit_reason: record.last_error.clone(),
        };
        let snapshot = GatewaySnapshot {
            transport: TransportId::WireGuard,
            capabilities: crate::gateway_transport::TransportCapabilities::for_transport(
                TransportId::WireGuard,
            ),
            health,
            policy: record.policy,
            traffic,
            peers: record.peers.clone(),
            lifecycle: Some(lifecycle),
            recovery: GatewayRecoverySnapshot {
                status: if record.last_error.is_some() {
                    "degraded".into()
                } else {
                    "not_needed".into()
                },
                errors: record.last_error.iter().cloned().collect(),
            },
        };
        from_snapshot(
            "wireguard_daemon",
            &snapshot,
            record.listen_addr.map(|addr| format!("UDP {addr}")),
            Some(record.updated_at_ms),
            record.last_error.clone(),
            now_ms,
            alive,
        )
    }

    pub(super) fn singbox_status_from_web(
        status: gateway_run::SingBoxWebStatus,
        now_ms: i64,
    ) -> GatewayUiStatus {
        let Some(snapshot) = status.status.snapshot.as_ref() else {
            return empty_status(true, "singbox_supervisor", "unknown", status.error);
        };
        let alive = matches!(
            status.status.health,
            GatewayHealth::Running | GatewayHealth::Starting | GatewayHealth::Stopping
        );
        from_snapshot(
            "singbox_supervisor",
            snapshot,
            Some(status.listen_endpoint),
            Some(status.state_updated_at_ms),
            status.error,
            now_ms,
            alive,
        )
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::gateway_transport::{
        GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
        PeerContext, TrafficCounters, TrafficCountersStatus, TrafficObservability, TrafficPolicy,
        TransportId,
    };
    use crate::wireguard_daemon::DaemonState;

    fn wireguard_record() -> DaemonState {
        let recent = PeerContext::wireguard_transport_confirmed(
            "peer-public-key-recent",
            "10.7.0.2".parse().unwrap(),
        )
        .with_display_name("Phone");
        let mut recent = recent;
        recent.last_handshake_at_ms = Some(100_000);
        recent.rx_bytes = 2048;
        recent.tx_bytes = 4096;
        let mut old = PeerContext::wireguard_transport_confirmed(
            "peer-public-key-old",
            "10.7.0.3".parse().unwrap(),
        );
        old.last_handshake_at_ms = Some(1_000);
        old.last_error = Some("handshake timeout".into());
        DaemonState {
            pid: 42,
            pid_command: "proxybot gateway wireguard-daemon".into(),
            pid_started: "Thu Jan 1 00:00:00 2026".into(),
            instance_id: "wg-ui-test".into(),
            started_at_ms: 1_000,
            transport: "wireguard".into(),
            listen_addr: Some("0.0.0.0:51820".parse().unwrap()),
            health: "running".into(),
            server_public_key: "server-key".into(),
            peers: vec![recent, old],
            policy: TrafficPolicy::new(false),
            traffic: TrafficObservability {
                policy: crate::gateway_transport::TransportTrafficPolicy::wireguard(),
                counters: TrafficCounters {
                    http_captured: Some(2),
                    https_captured: Some(1),
                    dns_queries: Some(4),
                    dns_relayed: Some(3),
                    dns_direct: Some(0),
                    dns_failures: Some(1),
                    udp_direct: Some(0),
                    udp_blocked: Some(5),
                    quic_direct: Some(0),
                    quic_blocked: Some(2),
                    ipv6_dropped: Some(1),
                    other_dropped: Some(0),
                    rejected_packets: Some(0),
                },
                counters_status: TrafficCountersStatus::Live,
                updated_at_ms: Some(150_000),
            },
            tcp_active: 1,
            tcp_accepted: 3,
            tcp_completed: 2,
            tcp_dropped: 0,
            http_captured: 2,
            https_captured: 1,
            dns_queries: 4,
            dns_relayed: 3,
            dns_failures: 1,
            rejected_packets: 0,
            ipv6_dropped: 1,
            udp_blocked: 5,
            quic_blocked: 2,
            other_dropped: 0,
            unsupported_protocol_dropped: 5,
            last_error: None,
            updated_at_ms: 160_000,
        }
    }

    #[test]
    fn wireguard_status_exposes_typed_policy_counters_peers_and_timeline() {
        let record = wireguard_record();
        let status = super::inner::wireguard_status_from_record(&record, true, 200_000);
        assert!(status.supported);
        assert!(status.available);
        assert_eq!(status.source, "wireguard_daemon");
        assert_eq!(status.transport.as_deref(), Some("wireguard"));
        assert_eq!(status.health, "running");
        assert_eq!(status.listen_endpoint.as_deref(), Some("UDP 0.0.0.0:51820"));
        assert!(!status.requested_policy.block_quic);
        assert_eq!(status.state_updated_at_ms, Some(160_000));
        assert_eq!(status.peer_online_window_ms, PEER_ONLINE_WINDOW_MS);

        let traffic = status.traffic.as_ref().unwrap();
        assert_eq!(traffic.policy.http.handling, "captured");
        assert_eq!(traffic.policy.http.inspection, "inspected");
        assert_eq!(traffic.policy.https.handling, "captured");
        assert_eq!(traffic.policy.dns.handling, "relay");
        assert_eq!(traffic.policy.dns.inspection, "uninspected");
        assert_eq!(traffic.policy.udp.handling, "blocked");
        assert_eq!(traffic.policy.udp.inspection, "uninspected");
        assert_eq!(traffic.policy.quic.handling, "blocked");
        assert_eq!(traffic.policy.quic.inspection, "uninspected");
        assert_eq!(traffic.policy.ipv6.handling, "blocked");
        assert_eq!(traffic.policy.ipv6.inspection, "uninspected");
        assert_ne!(traffic.policy.udp.handling, "direct");
        assert_ne!(traffic.policy.quic.handling, "direct");
        assert_eq!(traffic.counters.http_captured, Some(2));
        assert_eq!(traffic.counters.https_captured, Some(1));
        assert_eq!(traffic.counters.dns_relayed, Some(3));
        assert_eq!(traffic.counters.udp_blocked, Some(5));
        assert_eq!(traffic.counters.quic_blocked, Some(2));
        assert_eq!(traffic.counters.udp_direct, Some(0));
        assert_eq!(traffic.counters.quic_direct, Some(0));
        assert_eq!(traffic.counters_status, "live");
        assert_eq!(traffic.updated_at_ms, Some(150_000));

        assert_eq!(status.peers.len(), 2);
        let recent = &status.peers[0];
        assert_eq!(recent.identity, "confirmed");
        assert_eq!(recent.display_name.as_deref(), Some("Phone"));
        assert!(
            recent.online,
            "handshake 100s ago is within the 180s heuristic"
        );
        assert_eq!(recent.rx_bytes, 2048);
        assert_eq!(recent.tx_bytes, 4096);
        assert_eq!(recent.tunnel_addr.as_deref(), Some("10.7.0.2"));
        let old = &status.peers[1];
        assert_eq!(old.identity, "confirmed");
        assert!(!old.online, "handshake long ago is not online");
        assert_eq!(old.last_error.as_deref(), Some("handshake timeout"));

        let lifecycle = status.lifecycle.as_ref().unwrap();
        assert_eq!(lifecycle.instance_id, "wg-ui-test");
        assert_eq!(lifecycle.supervisor_pid, 42);
        assert_eq!(lifecycle.started_at_ms, 1_000);
        assert_eq!(lifecycle.last_heartbeat_at_ms, 160_000);
        assert!(status.recovery.errors.is_empty());
        let kinds: Vec<&str> = status
            .timeline
            .iter()
            .map(|entry| entry.kind.as_str())
            .collect();
        assert!(kinds.contains(&"instance_started"));
        assert!(kinds.contains(&"state_updated"));
        assert!(kinds.contains(&"counters_updated"));
        assert!(kinds.contains(&"peer_handshake"));
        let timestamps: Vec<i64> = status.timeline.iter().map(|entry| entry.at_ms).collect();
        let mut sorted = timestamps.clone();
        sorted.sort_by(|a, b| b.cmp(a));
        assert_eq!(timestamps, sorted, "timeline must be newest-first");

        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["traffic"]["policy"]["quic"]["handling"], "blocked");
        assert_eq!(
            json["traffic"]["policy"]["quic"]["inspection"],
            "uninspected"
        );
        assert_eq!(json["traffic"]["counters"]["quic_blocked"], 2);
        assert!(json["traffic"]["counters"]["udp_direct"].is_number());
    }

    #[test]
    fn stale_wireguard_state_marks_health_and_counters_stale_and_peers_offline() {
        let record = wireguard_record();
        let status = super::inner::wireguard_status_from_record(&record, false, 200_000);
        assert_eq!(status.health, "stale");
        assert_eq!(status.source, "wireguard_daemon");
        let traffic = status.traffic.as_ref().unwrap();
        assert_eq!(traffic.counters_status, "stale");
        assert_eq!(traffic.updated_at_ms, Some(150_000));
        assert!(status.peers.iter().all(|peer| !peer.online));
    }

    #[test]
    fn singbox_status_reports_policy_and_unknown_counters_without_fabricating_zeros() {
        let snapshot = GatewaySnapshot {
            transport: TransportId::SingBox,
            capabilities: crate::gateway_transport::TransportCapabilities::singbox(),
            health: GatewayHealth::Running,
            policy: TrafficPolicy::new(true),
            traffic: TrafficObservability::singbox(true),
            peers: vec![PeerContext::inferred_source_ip(
                TransportId::SingBox,
                "192.0.2.10".parse().unwrap(),
            )
            .with_display_name("Tablet")],
            lifecycle: Some(GatewayLifecycleSnapshot {
                instance_id: "sb-ui-test".into(),
                supervisor_pid: 7,
                child_pid: Some(8),
                started_at: 10_000,
                last_heartbeat_at: 20_000,
                exit_code: None,
                exit_signal: None,
                exit_reason: None,
            }),
            recovery: GatewayRecoverySnapshot {
                status: "not_needed".into(),
                errors: Vec::new(),
            },
        };
        let status = super::inner::from_snapshot(
            "singbox_supervisor",
            &snapshot,
            Some("TUN utun6 · tunnel 10.255.0.1 -> 10.255.0.2".into()),
            Some(20_000),
            None,
            30_000,
            true,
        );
        assert_eq!(status.transport.as_deref(), Some("singbox"));
        assert!(status.requested_policy.block_quic);
        let traffic = status.traffic.as_ref().unwrap();
        assert_eq!(traffic.policy.dns.handling, "direct");
        assert_eq!(traffic.policy.dns.inspection, "uninspected");
        assert_eq!(traffic.policy.quic.handling, "blocked");
        assert_eq!(traffic.policy.quic.inspection, "uninspected");
        assert_eq!(traffic.policy.ipv6.handling, "unsupported");
        assert_eq!(traffic.counters, GatewayCountersView::default());
        assert_eq!(traffic.counters.http_captured, None);
        assert_eq!(traffic.counters.dns_relayed, None);
        assert_eq!(traffic.counters.quic_blocked, None);
        assert_eq!(traffic.counters_status, "unknown");
        assert_eq!(traffic.updated_at_ms, None);
        assert_eq!(status.peers.len(), 1);
        assert_eq!(status.peers[0].identity, "inferred");
        assert!(!status.peers[0].online);
        assert_eq!(status.timeline[0].kind, "state_updated");
        let json = serde_json::to_value(&status).unwrap();
        assert!(json["traffic"]["counters"]["http_captured"].is_null());
        assert_eq!(json["traffic"]["counters_status"], "unknown");
    }

    #[test]
    fn empty_and_unsupported_status_do_not_claim_a_transport() {
        let empty = empty_status(true, "none", "stopped", None);
        assert!(empty.supported);
        assert!(!empty.available);
        assert_eq!(empty.transport, None);
        assert_eq!(empty.traffic, None);
        assert!(empty.peers.is_empty());
        let unsupported = current_status(Path::new("/nonexistent-proxybot-ui-test"));
        if cfg!(target_os = "macos") {
            assert!(unsupported.supported);
        } else {
            assert!(!unsupported.supported);
            assert_eq!(unsupported.source, "unsupported");
            assert_eq!(unsupported.transport, None);
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod core_parity_tests {
    //! PB2-D1a-R (MIN-46) differential checks against `proxybot_core`'s
    //! `/api/gateway/status` projection and freshness helpers.

    use super::inner;
    use crate::gateway_transport::{
        GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
        PeerContext, TrafficCounters, TrafficCountersStatus, TrafficObservability, TrafficPolicy,
        TransportCapabilities, TransportId, TransportTrafficPolicy,
    };
    use crate::wireguard_daemon::DaemonState;
    use proxybot_core as core;
    use serde::de::DeserializeOwned;
    use serde::Serialize;

    fn json_parity<M: Serialize, C: DeserializeOwned + Serialize>(minimal: &M, label: &str) -> C {
        let text = serde_json::to_string(minimal).unwrap();
        let converted: C = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{label}: minimal view must deserialize into core: {e}"));
        assert_eq!(
            serde_json::to_string(&converted).unwrap(),
            text,
            "{label}: core JSON field set/order differs from Lite"
        );
        converted
    }

    fn record(health: &str, traffic_status: TrafficCountersStatus) -> DaemonState {
        let mut peer = PeerContext::wireguard_transport_confirmed(
            "peer-public-key",
            "10.7.0.2".parse().unwrap(),
        )
        .with_display_name("Phone");
        peer.last_handshake_at_ms = Some(100_000);
        peer.rx_bytes = 2048;
        peer.tx_bytes = 4096;
        DaemonState {
            pid: 42,
            pid_command: "proxybot gateway wireguard-daemon".into(),
            pid_started: "Thu Jan 1 00:00:00 2026".into(),
            instance_id: "wg-parity".into(),
            started_at_ms: 1_000,
            transport: "wireguard".into(),
            listen_addr: Some("0.0.0.0:51820".parse().unwrap()),
            health: health.into(),
            server_public_key: "server".into(),
            peers: vec![peer],
            policy: TrafficPolicy::new(true),
            traffic: TrafficObservability {
                policy: TransportTrafficPolicy::wireguard(),
                counters: TrafficCounters {
                    http_captured: Some(2),
                    https_captured: Some(1),
                    dns_queries: Some(4),
                    dns_relayed: Some(3),
                    dns_direct: Some(0),
                    dns_failures: Some(1),
                    udp_direct: Some(0),
                    udp_blocked: Some(5),
                    quic_direct: Some(0),
                    quic_blocked: Some(2),
                    ipv6_dropped: Some(1),
                    other_dropped: Some(0),
                    rejected_packets: Some(0),
                },
                counters_status: traffic_status,
                updated_at_ms: Some(1_500),
            },
            tcp_active: 1,
            tcp_accepted: 3,
            tcp_completed: 2,
            tcp_dropped: 0,
            http_captured: 2,
            https_captured: 1,
            dns_queries: 4,
            dns_relayed: 3,
            dns_failures: 1,
            rejected_packets: 0,
            ipv6_dropped: 1,
            udp_blocked: 5,
            quic_blocked: 2,
            other_dropped: 0,
            unsupported_protocol_dropped: 0,
            last_error: None,
            updated_at_ms: 1_600,
        }
    }

    fn core_view_from_record(record: &DaemonState, alive: bool, now: i64) -> core::GatewayUiStatus {
        let mut core_snapshot = core::GatewaySnapshot {
            transport: core::TransportId::WireGuard,
            capabilities: core::TransportCapabilities::for_transport(core::TransportId::WireGuard),
            health: core::GatewayHealth::from_persisted_state(&record.health),
            policy: core::TrafficPolicy::new(record.policy.block_quic),
            traffic: serde_json::from_value(serde_json::to_value(&record.traffic).unwrap())
                .unwrap(),
            peers: serde_json::from_value(serde_json::to_value(&record.peers).unwrap()).unwrap(),
            lifecycle: Some(core::GatewayLifecycleSnapshot {
                instance_id: record.instance_id.clone(),
                supervisor_pid: record.pid,
                child_pid: None,
                started_at: record.started_at_ms,
                last_heartbeat_at: record.updated_at_ms,
                exit_code: None,
                exit_signal: None,
                exit_reason: record.last_error.clone(),
            }),
            recovery: core::GatewayRecoverySnapshot {
                status: if record.last_error.is_some() {
                    "degraded".into()
                } else {
                    "not_needed".into()
                },
                errors: record.last_error.iter().cloned().collect(),
            },
        };
        core::normalize_snapshot_freshness(&mut core_snapshot, alive);
        core::GatewayUiStatus::from_snapshot(
            "wireguard_daemon",
            &core_snapshot,
            record.listen_addr.map(|addr| format!("UDP {addr}")),
            Some(record.updated_at_ms),
            record.last_error.clone(),
            now,
            alive,
        )
    }

    #[test]
    fn wireguard_status_record_projection_and_freshness_match_core() {
        let now = 200_000;
        for health in ["running", "stopped", "starting", "exited", "garbage"] {
            for alive in [true, false] {
                for counter_status in [
                    TrafficCountersStatus::Live,
                    TrafficCountersStatus::Stale,
                    TrafficCountersStatus::Unknown,
                ] {
                    let record = record(health, counter_status);
                    let lite = inner::wireguard_status_from_record(&record, alive, now);
                    assert_eq!(
                        lite.health,
                        core::wireguard_health_for_view(alive, &record.health).as_str(),
                        "health helper parity health={health} alive={alive}"
                    );
                    let _: core::GatewayUiStatus =
                        json_parity(&lite, "GatewayUiStatus::wireguard_record");
                    let core_view = core_view_from_record(&record, alive, now);
                    assert_eq!(
                        serde_json::to_string(&core_view).unwrap(),
                        serde_json::to_string(&lite).unwrap(),
                        "core projection/freshness drift health={health} alive={alive} counters={counter_status:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn singbox_snapshot_projection_matches_core() {
        let snapshot = GatewaySnapshot {
            transport: TransportId::SingBox,
            capabilities: TransportCapabilities::singbox(),
            health: GatewayHealth::Running,
            policy: TrafficPolicy::new(true),
            traffic: TrafficObservability::singbox(true),
            peers: vec![PeerContext::inferred_source_ip(
                TransportId::SingBox,
                "192.0.2.10".parse().unwrap(),
            )
            .with_display_name("Tablet")],
            lifecycle: Some(GatewayLifecycleSnapshot {
                instance_id: "sb-parity".into(),
                supervisor_pid: 7,
                child_pid: Some(8),
                started_at: 10_000,
                last_heartbeat_at: 20_000,
                exit_code: None,
                exit_signal: None,
                exit_reason: None,
            }),
            recovery: GatewayRecoverySnapshot {
                status: "not_needed".into(),
                errors: Vec::new(),
            },
        };
        for alive in [true, false] {
            for now in [20_000, 30_000, 200_000] {
                let lite = inner::from_snapshot(
                    "singbox_supervisor",
                    &snapshot,
                    Some("TUN utun6 · tunnel 10.255.0.1 -> 10.255.0.2".into()),
                    Some(20_000),
                    None,
                    now,
                    alive,
                );
                let lite_core: core::GatewayUiStatus =
                    json_parity(&lite, "GatewayUiStatus::from_snapshot");
                let core_snapshot: core::GatewaySnapshot =
                    json_parity(&snapshot, "GatewaySnapshot");
                let core_view = core::GatewayUiStatus::from_snapshot(
                    "singbox_supervisor",
                    &core_snapshot,
                    Some("TUN utun6 · tunnel 10.255.0.1 -> 10.255.0.2".into()),
                    Some(20_000),
                    None,
                    now,
                    alive,
                );
                assert_eq!(
                    core_view, lite_core,
                    "from_snapshot drift alive={alive} now={now}"
                );
                assert_eq!(
                    serde_json::to_string(&core_view).unwrap(),
                    serde_json::to_string(&lite).unwrap()
                );
            }
        }
    }

    #[test]
    fn empty_and_unsupported_gateway_statuses_match_core() {
        let empty = super::empty_status(true, "none", "stopped", None);
        let core_empty: core::GatewayUiStatus = json_parity(&empty, "GatewayUiStatus::empty");
        assert_eq!(
            core_empty,
            core::empty_gateway_status(true, "none", "stopped", None)
        );
        #[cfg(not(target_os = "macos"))]
        {
            let unsupported = super::empty_status(false, "unsupported", "unsupported", Some("Gateway is supported on macOS only; explicit HTTP proxy mode is available on this platform.".into()));
            let core_unsupported: core::GatewayUiStatus =
                json_parity(&unsupported, "GatewayUiStatus::unsupported");
            assert_eq!(core_unsupported, core::unsupported_gateway_status());
        }
        let peer_window = super::PEER_ONLINE_WINDOW_MS;
        assert_eq!(peer_window, core::PEER_ONLINE_WINDOW_MS);
        let lite_default = super::GatewayUiStatus::default();
        let core_default: core::GatewayUiStatus =
            json_parity(&lite_default, "GatewayUiStatus::default");
        assert_eq!(core_default, core::GatewayUiStatus::default());
    }
}
