//! Read-only Gateway status contract for the embedded local web UI.
//!
//! The DTO family and pure snapshot projections live in `proxybot-core`; this
//! module only collects platform runtime status (WireGuard daemon state and the
//! sing-box supervisor) and feeds it through the shared projection.

#[allow(unused_imports)]
pub use proxybot_core::{
    empty_gateway_status, unsupported_gateway_status, GatewayCountersView, GatewayLifecycleView,
    GatewayPathPolicyView, GatewayPeerView, GatewayRecoveryView, GatewayRequestedPolicyView,
    GatewayTimelineEntry, GatewayTrafficPolicyView, GatewayTrafficView, GatewayUiStatus,
    PEER_ONLINE_WINDOW_MS,
};
use std::path::Path;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

#[cfg(test)]
fn empty_status(
    supported: bool,
    source: &str,
    health: &str,
    error: Option<String>,
) -> GatewayUiStatus {
    empty_gateway_status(supported, source, health, error)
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
        unsupported_gateway_status()
    }
}

#[cfg(target_os = "macos")]
mod inner {
    use super::*;
    use crate::gateway::run as gateway_run;
    use crate::gateway::transport::{
        GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
        TransportCapabilities, TransportId,
    };
    use crate::gateway::wireguard_daemon::{web_state, DaemonState};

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
        empty_gateway_status(true, "none", "stopped", None)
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
        GatewayUiStatus::from_snapshot(
            source,
            snapshot,
            listen_endpoint,
            state_updated_at_ms,
            error,
            now_ms,
            alive,
        )
    }

    pub(super) fn wireguard_status_from_record(
        record: &DaemonState,
        alive: bool,
        now_ms: i64,
    ) -> GatewayUiStatus {
        let mut snapshot = GatewaySnapshot {
            transport: TransportId::WireGuard,
            capabilities: TransportCapabilities::for_transport(TransportId::WireGuard),
            health: GatewayHealth::from_persisted_state(&record.health),
            policy: record.policy,
            traffic: record.traffic.clone(),
            flow_evidence: proxybot_core::FlowEvidenceSummary::from_snapshot(&record.flow_evidence),
            flow_capture_error: None,
            peers: record.peers.clone(),
            lifecycle: Some(GatewayLifecycleSnapshot {
                instance_id: record.instance_id.clone(),
                supervisor_pid: record.pid,
                child_pid: None,
                started_at: record.started_at_ms,
                last_heartbeat_at: record.updated_at_ms,
                exit_code: None,
                exit_signal: None,
                exit_reason: record.last_error.clone(),
            }),
            recovery: GatewayRecoverySnapshot {
                status: if record.last_error.is_some() {
                    "degraded".into()
                } else {
                    "not_needed".into()
                },
                errors: record.last_error.iter().cloned().collect(),
            },
        };
        proxybot_core::normalize_snapshot_freshness(&mut snapshot, alive);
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
            return empty_gateway_status(true, "singbox_supervisor", "unknown", status.error);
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
    use crate::gateway::transport::{
        GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
        PeerContext, TrafficCounters, TrafficCountersStatus, TrafficObservability, TrafficPolicy,
        TransportId,
    };
    use crate::gateway::wireguard_daemon::DaemonState;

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
                policy: crate::gateway::transport::TransportTrafficPolicy::wireguard(),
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
            flow_evidence: proxybot_core::FlowEvidenceSnapshot::unavailable(),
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
        assert_eq!(traffic.policy.tcp_other.handling, "blocked");
        assert_eq!(traffic.policy.tcp_other.inspection, "uninspected");
        assert_eq!(traffic.policy.dns.handling, "relay");
        assert_eq!(traffic.policy.dns.inspection, "uninspected");
        assert_eq!(traffic.policy.udp.handling, "blocked");
        assert_eq!(traffic.policy.udp.inspection, "uninspected");
        assert_eq!(traffic.policy.quic.handling, "blocked");
        assert_eq!(traffic.policy.quic.inspection, "uninspected");
        assert_eq!(traffic.policy.ipv4_other.handling, "blocked");
        assert_eq!(traffic.policy.ipv4_other.inspection, "uninspected");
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
    fn wireguard_flow_evidence_projection_is_aggregate_only() {
        let mut record = wireguard_record();
        record.flow_evidence = proxybot_core::FlowEvidenceSnapshot {
            records: vec![proxybot_core::FlowRecord {
                layer: proxybot_core::EvidenceLayer::L4Flow,
                tuple: proxybot_core::FlowTuple {
                    source_ip: Some("192.0.2.10".parse().unwrap()),
                    destination_port: Some(443),
                    ..proxybot_core::FlowTuple::default()
                },
                ..proxybot_core::FlowRecord::default()
            }],
            counters: proxybot_core::FlowEvidenceCounters {
                l3_packets: Some(2),
                l3_bytes: Some(120),
                l4_flows: Some(1),
                l4_packets: Some(1),
                l4_bytes: Some(60),
                ..proxybot_core::FlowEvidenceCounters::default()
            },
            freshness: proxybot_core::EvidenceFreshness::Live,
            updated_at_ms: Some(1_500),
        };
        let status = super::inner::wireguard_status_from_record(&record, true, 200_000);
        assert_eq!(status.flow_evidence.freshness, "live");
        assert_eq!(status.flow_evidence.counters.l3_packets, Some(2));
        assert_eq!(status.flow_evidence.counters.l3_bytes, Some(120));
        assert_eq!(status.flow_evidence.counters.l4_flows, Some(1));
        assert_eq!(status.flow_evidence.counters.l4_packets, Some(1));
        assert_eq!(status.flow_evidence.counters.l4_bytes, Some(60));
        assert_eq!(status.flow_evidence.updated_at_ms, Some(1_500));
        assert_eq!(status.flow_evidence.scope, "l3_l4_metadata_only");
        assert!(!status.flow_evidence.application_plaintext);
        let json = serde_json::to_string(&status).unwrap();
        assert!(!json.contains("records"));
        assert!(!json.contains("192.0.2.10"));
        assert!(!json.contains("destination_port"));
        assert!(!json.contains("payload"));

        let stale = super::inner::wireguard_status_from_record(&record, false, 200_000);
        assert_eq!(stale.flow_evidence.freshness, "stale");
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
            capabilities: crate::gateway::transport::TransportCapabilities::singbox(),
            health: GatewayHealth::Running,
            policy: TrafficPolicy::new(true),
            traffic: TrafficObservability::singbox(true),
            flow_evidence: proxybot_core::FlowEvidenceSummary::default(),
            flow_capture_error: None,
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
        assert_eq!(traffic.policy.tcp_other.handling, "direct");
        assert_eq!(traffic.policy.tcp_other.inspection, "uninspected");
        assert_eq!(traffic.policy.quic.handling, "blocked");
        assert_eq!(traffic.policy.quic.inspection, "uninspected");
        assert_eq!(traffic.policy.ipv4_other.handling, "unknown");
        assert_eq!(traffic.policy.ipv4_other.inspection, "unknown");
        assert_eq!(traffic.policy.ipv6.handling, "unknown");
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
        let empty = empty_gateway_status(true, "none", "stopped", None);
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
    use crate::gateway::transport::{
        GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
        PeerContext, TrafficCounters, TrafficCountersStatus, TrafficObservability, TrafficPolicy,
        TransportCapabilities, TransportId, TransportTrafficPolicy,
    };
    use crate::gateway::wireguard_daemon::DaemonState;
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
            flow_evidence: proxybot_core::FlowEvidenceSnapshot::unavailable(),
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
            flow_evidence: proxybot_core::FlowEvidenceSummary::from_snapshot(&record.flow_evidence),
            flow_capture_error: None,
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
            flow_evidence: proxybot_core::FlowEvidenceSummary::default(),
            flow_capture_error: None,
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
