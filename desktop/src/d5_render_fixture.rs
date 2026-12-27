//! Deterministic D5 render fixtures for the pure page models. These are text
//! renderings only (no Rune views, no production secrets, no bridge calls).

#![allow(dead_code)]

use proxybot_core::{
    CaCertificate, DeviceRecord, DeviceStatus, DeviceTransport, GatewayCountersView,
    GatewayLifecycleView, GatewayPeerView, GatewayRecoveryView, GatewayTimelineEntry,
    GatewayTrafficView, GatewayUiStatus, PEER_ONLINE_WINDOW_MS, SetupInfo, SourceGroups,
    SourceSummary, empty_gateway_status,
};

use crate::d5_models::{D5DangerousAction, DeviceFilter, DevicesPage, GatewayPage, SetupPage};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct D5RenderFixture {
    pub page: &'static str,
    pub state: &'static str,
    pub lines: Vec<String>,
}

fn device(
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
            .then_some("fixture-public-key".into()),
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

fn device_records() -> Vec<DeviceRecord> {
    vec![
        device(
            "dev-confirmed",
            "Phone",
            DeviceTransport::WireGuard,
            "wireguard_peer",
            "confirmed",
            DeviceStatus::Active,
        ),
        device(
            "dev-inferred",
            "LAN laptop",
            DeviceTransport::SingBox,
            "tun_source_ip",
            "inferred",
            DeviceStatus::Active,
        ),
        device(
            "dev-revoked",
            "Old phone",
            DeviceTransport::WireGuard,
            "wireguard_peer",
            "confirmed",
            DeviceStatus::Revoked,
        ),
    ]
}

fn sources() -> SourceGroups {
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

fn gateway_status(state: &'static str) -> GatewayUiStatus {
    let now = 10_000;
    let mut status = empty_gateway_status(true, "wireguard_daemon", "running", None);
    status.available = true;
    status.transport = Some("wireguard".into());
    status.listen_endpoint = Some("192.0.2.10:51820".into());
    status.traffic = Some(GatewayTrafficView {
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
        updated_at_ms: Some(now - 1_000),
        ..GatewayTrafficView::default()
    });
    status.peers = vec![GatewayPeerView {
        transport: "wireguard".into(),
        identity: "transport_confirmed".into(),
        transport_peer_id: Some("fixture-public-key".into()),
        tunnel_addr: Some("10.7.0.2".into()),
        source_ip: None,
        display_name: Some("Phone".into()),
        last_handshake_at_ms: Some(now - 500),
        rx_bytes: 1_234,
        tx_bytes: 567,
        last_error: None,
        online: true,
    }];
    status.lifecycle = Some(GatewayLifecycleView {
        instance_id: "gw-fixture".into(),
        supervisor_pid: 111,
        child_pid: Some(112),
        started_at_ms: 9_000,
        last_heartbeat_at_ms: now - 100,
    });
    status.recovery = GatewayRecoveryView {
        status: "success".into(),
        errors: Vec::new(),
    };
    status.timeline = vec![
        GatewayTimelineEntry {
            at_ms: now - 500,
            kind: "peer_handshake".into(),
            detail: "WireGuard handshake: Phone".into(),
        },
        GatewayTimelineEntry {
            at_ms: 9_000,
            kind: "instance_started".into(),
            detail: "Instance gw-fixture started".into(),
        },
    ];
    status.state_updated_at_ms = Some(now - 100);
    status.peer_online_window_ms = PEER_ONLINE_WINDOW_MS;
    match state {
        "stopped" => {
            let mut stopped = empty_gateway_status(true, "none", "stopped", None);
            stopped.traffic = Some(GatewayTrafficView {
                counters_status: "unknown".into(),
                ..GatewayTrafficView::default()
            });
            stopped.recovery = GatewayRecoveryView {
                status: "not_needed".into(),
                errors: Vec::new(),
            };
            stopped
        }
        "stale" => {
            status.health = "stale".into();
            if let Some(traffic) = status.traffic.as_mut() {
                traffic.counters_status = "stale".into();
                traffic.updated_at_ms = Some(now - 600_000);
            }
            status.recovery = GatewayRecoveryView {
                status: "success".into(),
                errors: vec!["counters are stale; no fresh sample".into()],
            };
            status
        }
        "error" => {
            status.health = "recovery_failed".into();
            status.error = Some("gateway recovery failed; sudo proxybot gateway stop".into());
            status.recovery = GatewayRecoveryView {
                status: "failed".into(),
                errors: vec!["network restore failed".into()],
            };
            status
        }
        _ => status,
    }
}

fn setup_info() -> SetupInfo {
    SetupInfo {
        platform: "macos".into(),
        data_dir: "/tmp/proxybot-d5-fixture".into(),
        passthrough_path: "/tmp/proxybot-d5-fixture/rules/passthrough.txt".into(),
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

pub fn device_fixtures() -> Vec<D5RenderFixture> {
    let records = device_records();
    let sources = sources();
    let mut fixtures = Vec::new();
    for (state, filter) in [
        ("all", DeviceFilter::All),
        ("confirmed", DeviceFilter::Confirmed),
        ("inferred", DeviceFilter::Inferred),
        ("unknown", DeviceFilter::Unknown),
        ("revoked_history", DeviceFilter::Revoked),
    ] {
        let mut page = DevicesPage::from_engine(&records, &sources);
        page.set_filter(filter);
        fixtures.push(D5RenderFixture {
            page: "devices",
            state,
            lines: page.render_lines(),
        });
    }
    let mut detail = DevicesPage::from_engine(&records, &sources);
    detail.select("dev-confirmed");
    fixtures.push(D5RenderFixture {
        page: "devices",
        state: "detail",
        lines: detail.render_lines(),
    });
    let mut confirm = DevicesPage::from_engine(&records, &sources);
    confirm.request_confirmation(D5DangerousAction::RevokeDevice {
        device_id: "dev-confirmed".into(),
    });
    confirm.confirm_confirmation();
    fixtures.push(D5RenderFixture {
        page: "devices",
        state: "revoke_confirmation",
        lines: confirm.render_lines(),
    });
    fixtures
}

pub fn gateway_fixtures() -> Vec<D5RenderFixture> {
    let now = 10_000;
    ["running", "stopped", "stale", "error"]
        .into_iter()
        .map(|state| {
            let mut page = GatewayPage::from_status(&gateway_status(state), now);
            if state == "error" {
                page.request_confirmation(D5DangerousAction::GatewayStop {
                    transport: proxybot_core::TransportId::WireGuard,
                });
            }
            D5RenderFixture {
                page: "gateway",
                state,
                lines: page.render_lines(),
            }
        })
        .collect()
}

pub fn setup_fixture() -> D5RenderFixture {
    let mut page = SetupPage::from_setup(&setup_info());
    page.attach_ca_certificate(CaCertificate {
        pem: "-----BEGIN CERTIFICATE-----\nfixture-public-cert\n-----END CERTIFICATE-----\n".into(),
    });
    page.apply_peers(&[proxybot_engine::gateway::wireguard_peer::PeerSummary {
        id: "peer-fixture".into(),
        name: "Phone".into(),
        status: proxybot_engine::gateway::wireguard_peer::PeerStatus::Active,
        tunnel_ip: "10.7.0.2".parse().unwrap(),
        public_key: Some("fixture-public-key".into()),
        generation: 1,
        created_at_ms: 1_000,
        updated_at_ms: 1_000,
        issued_endpoint: "192.0.2.10:51820".into(),
        issued_endpoint_auto: true,
    }]);
    D5RenderFixture {
        page: "setup",
        state: "proxy_ca_peer_list",
        lines: page.render_lines(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_fixture_covers_devices_gateway_and_setup_states() {
        let devices = device_fixtures();
        for state in [
            "all",
            "confirmed",
            "inferred",
            "unknown",
            "revoked_history",
            "detail",
            "revoke_confirmation",
        ] {
            let fixture = devices
                .iter()
                .find(|fixture| fixture.state == state)
                .unwrap_or_else(|| panic!("missing device fixture {state}"));
            assert!(!fixture.lines.is_empty());
        }
        let all = devices.iter().find(|f| f.state == "all").unwrap();
        let text = all.lines.join("\n");
        assert!(text.contains("confirmed (WireGuard public key)"));
        assert!(text.contains("inferred (TUN source IP)"));
        assert!(text.contains("revoked history"));
        assert!(text.contains("Unregistered source"));
        assert_eq!(
            all.lines
                .iter()
                .filter(|line| line.starts_with("device "))
                .count(),
            4
        );

        let gateways = gateway_fixtures();
        let running = gateways.iter().find(|f| f.state == "running").unwrap();
        let text = running.lines.join("\n");
        assert!(text.contains("WireGuard (Release Candidate, opt-in)"));
        assert!(text.contains("counters: status=live"));
        assert!(text.contains("timeline peer_handshake"));
        let stale = gateways.iter().find(|f| f.state == "stale").unwrap();
        assert!(stale.lines.join("\n").contains("status=stale"));
        let error = gateways.iter().find(|f| f.state == "error").unwrap();
        let text = error.lines.join("\n");
        assert!(text.contains("recovery_failed"));
        assert!(text.contains("confirmation pending: stop WireGuard"));

        let setup = setup_fixture();
        let text = setup.lines.join("\n");
        assert!(text.contains("proxy http=192.0.2.10:18088"));
        assert!(text.contains("ca url="));
        assert!(text.contains("peer-fixture"));
        assert!(!text.contains("BEGIN CERTIFICATE"));
        assert!(!text.contains("PrivateKey"));
    }
}
