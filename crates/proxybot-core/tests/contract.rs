//! Contract/golden tests for the Lite behavior baseline.
//!
//! The `lite-api-*.json` fixtures are normalized copies of real responses
//! captured from `proxybot start --no-open` at main `ee6f963` (the `minimal/`
//! tree is byte-identical to `51204db`). The schema fixture comes from the
//! same smoke database. The other fixtures encode behavior asserted by the
//! existing Lite tests (`store::tests`, `device_registry::tests`,
//! `gateway_ui::tests`, `gateway_transport::tests`).

use std::cmp::Reverse;
use std::fs;

use proxybot_core::*;
use serde::Deserialize;
use serde_json::{json, Value};

fn fixture_text(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

fn fixture(name: &str) -> Value {
    serde_json::from_str(&fixture_text(name)).expect("fixture is JSON")
}

fn roundtrip<T>(value: &Value) -> T
where
    T: serde::de::DeserializeOwned + serde::Serialize,
{
    let parsed: T = serde_json::from_value(value.clone()).expect("fixture deserializes");
    let again = serde_json::to_value(&parsed).expect("fixture serializes");
    assert_eq!(&again, value, "serialization must match the Lite JSON");
    parsed
}

#[test]
fn setup_dto_matches_captured_lite_response() {
    let v = fixture("lite-api-setup.json");
    let info: SetupInfo = roundtrip(&v);
    assert_eq!(info.platform, "macos");
    assert_eq!(info.proxy_port, 18088);
    assert_eq!(info.transparent_port, 18089);
    assert_eq!(info.web_port, 18899);
    assert_eq!(info.ca_port, 18090);
    assert_eq!(info.ca_url, "http://198.18.0.1:18090/ca.crt");
    assert_eq!(info.ca_page_url, "http://198.18.0.1:18090/");
    assert!(!info.gateway_active);
    assert_eq!(info.quic_policy, "direct");
}

#[test]
fn request_page_and_source_groups_match_captured_lite_responses() {
    let page: RequestPage = roundtrip(&fixture("lite-api-requests-page.json"));
    assert_eq!(page.total, 1);
    assert!(page.next_cursor.is_none());
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!(row.id, 1);
    assert_eq!(row.source_type, "local_proxy");
    assert_eq!(row.method, "GET");
    assert_eq!(row.host, "127.0.0.1");
    assert_eq!(row.status, Some(200));
    assert_eq!(row.identity_source, "unknown");
    assert_eq!(row.confidence, "unknown");

    let groups: SourceGroups = roundtrip(&fixture("lite-api-source-groups.json"));
    assert_eq!(groups.unknown_count, 0);
    assert_eq!(groups.sources.len(), 1);
    assert_eq!(groups.sources[0].client_ip.as_deref(), Some("127.0.0.1"));
    assert_eq!(groups.sources[0].count, 1);
}

#[test]
fn empty_gateway_ws_tls_and_registry_shapes_match_captured_lite_responses() {
    let status: GatewayUiStatus = roundtrip(&fixture("lite-api-gateway-status.json"));
    assert_eq!(
        status,
        empty_gateway_status(true, "none", "stopped", None),
        "empty gateway status shape"
    );
    assert_eq!(status.peer_online_window_ms, 180_000);
    assert!(status.traffic.is_none());
    assert!(status.peers.is_empty());

    let ws: Vec<WsHost> = roundtrip(&fixture("lite-api-ws-hosts.json"));
    assert!(ws.is_empty());
    let tls: Vec<TlsHost> = roundtrip(&fixture("lite-api-tls-hosts.json"));
    assert!(tls.is_empty());
    let devices: Vec<DeviceRecord> = roundtrip(&fixture("lite-api-device-registry.json"));
    assert!(devices.is_empty());

    let unsupported = unsupported_gateway_status();
    assert!(!unsupported.supported);
    assert_eq!(unsupported.source, "unsupported");
    assert_eq!(unsupported.health, "unsupported");
    assert_eq!(unsupported.peer_online_window_ms, PEER_ONLINE_WINDOW_MS);
}

#[test]
fn device_records_cover_confirmed_inferred_and_revoked_identities() {
    let v = fixture("device-records.json");
    let records: Vec<DeviceRecord> = roundtrip(&v);
    assert_eq!(records.len(), 3);

    let confirmed = &records[0];
    assert_eq!(confirmed.transport, DeviceTransport::WireGuard);
    assert_eq!(confirmed.transport.as_str(), "wireguard");
    assert_eq!(
        confirmed.identity_source_typed(),
        Some(IdentitySource::WireGuardPeer)
    );
    assert_eq!(confirmed.confidence_typed(), Some(Confidence::Confirmed));
    assert_eq!(
        confirmed.public_key.as_deref(),
        Some("cHVibGljLWtleS1hAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")
    );
    assert_eq!(confirmed.tunnel_addr, Some("10.7.0.2".parse().unwrap()));
    assert!(confirmed.source_ip.is_none());
    assert!(!confirmed.is_revoked());
    assert_eq!(confirmed.session_count, 3);

    let inferred = &records[1];
    assert_eq!(inferred.transport, DeviceTransport::SingBox);
    assert_eq!(
        inferred.identity_source_typed(),
        Some(IdentitySource::TunSourceIp)
    );
    assert_eq!(inferred.confidence_typed(), Some(Confidence::Inferred));
    assert!(inferred.public_key.is_none());
    assert_eq!(inferred.source_ip, Some("192.168.50.23".parse().unwrap()));
    assert!(!inferred.is_revoked());

    let revoked = &records[2];
    assert_eq!(revoked.status, DeviceStatus::Revoked);
    assert!(revoked.is_revoked());
    assert!(revoked.revoked_at_ms.is_some());
    assert_eq!(revoked.confidence_typed(), Some(Confidence::Confirmed));

    // Unknown handoffs are not device records at all: they resolve to Unknown.
    let unknown: DeviceResolution = DeviceResolution::Unknown;
    assert_eq!(unknown, DeviceResolution::Unknown);
    assert_eq!(
        IdentitySource::parse("unknown"),
        Some(IdentitySource::Unknown)
    );
    assert_eq!(Confidence::parse("unknown"), Some(Confidence::Unknown));
    assert_eq!(IdentitySource::parse("not-a-source"), None);
    assert_eq!(Confidence::parse("transport_confirmed"), None);

    // Enums serialize to the persisted/API lowercase strings.
    assert_eq!(
        serde_json::to_value(DeviceTransport::WireGuard).unwrap(),
        json!("wireguard")
    );
    assert_eq!(
        serde_json::to_value(DeviceStatus::Revoked).unwrap(),
        json!("revoked")
    );
    assert_eq!(
        serde_json::to_value(IdentitySource::TunSourceIp).unwrap(),
        json!("tun_source_ip")
    );
    assert_eq!(
        serde_json::to_value(Confidence::Confirmed).unwrap(),
        json!("confirmed")
    );
    // Snapshot peer identity keeps Lite's long spelling; the UI view uses as_str().
    assert_eq!(
        serde_json::to_value(PeerIdentity::InferredSourceIp).unwrap(),
        json!("inferred_source_ip")
    );
    assert_eq!(PeerIdentity::InferredSourceIp.as_str(), "inferred");
    assert_eq!(PeerIdentity::TransportConfirmed.as_str(), "confirmed");
    assert_eq!(PeerIdentity::Unknown.as_str(), "unknown");
}

#[test]
fn device_identity_keys_match_lite_rules() {
    // Length-prefixed parts mean a colon inside a public key cannot collide.
    assert_eq!(
        wireguard_identity_key("public-key-a"),
        format!("wireguard:{}:public-key-a", "public-key-a".len())
    );
    assert_ne!(wireguard_identity_key("a:b"), wireguard_identity_key("a"));
    let ip: std::net::IpAddr = "10.7.0.2".parse().unwrap();
    let key = tun_identity_key("en0/net-a", "gw-1", 10, ip);
    assert_eq!(key, "singbox:tun:9:en0/net-a:4:gw-1:10:10.7.0.2");
    // Reused IP in a different generation is a different identity.
    assert_ne!(key, tun_identity_key("en0/net-a", "gw-1", 11, ip));
    assert_ne!(key, tun_identity_key("en0/net-a", "gw-2", 10, ip));
    assert_ne!(key, tun_identity_key("en0/net-b", "gw-1", 10, ip));
}

#[test]
fn display_name_and_notes_validation_matches_lite_limits() {
    assert_eq!(normalize_display_name("  Phone A  ").unwrap(), "Phone A");
    let max = "a".repeat(MAX_DISPLAY_NAME_CHARS);
    assert_eq!(normalize_display_name(&max).unwrap(), max);
    for bad in [
        "",
        "   ",
        "a\nb",
        &format!("{}x", "a".repeat(MAX_DISPLAY_NAME_CHARS)),
    ] {
        let err = normalize_display_name(bad).unwrap_err();
        assert_eq!(err.kind(), CoreErrorKind::InvalidInput);
        assert_eq!(
            err.to_string(),
            "display name must be 1..=64 non-control characters"
        );
    }
    let notes_max = "n".repeat(MAX_NOTES_CHARS);
    assert_eq!(validate_notes(&notes_max).unwrap(), notes_max);
    assert_eq!(validate_notes("").unwrap(), "");
    for bad in ["null\0byte".to_string(), "n".repeat(MAX_NOTES_CHARS + 1)] {
        let err = validate_notes(&bad).unwrap_err();
        assert_eq!(
            err.to_string(),
            "notes must be at most 1024 characters and contain no NUL"
        );
    }
}

#[test]
fn list_filter_matches_existing_lite_sql_and_live_semantics() {
    #[derive(Deserialize)]
    struct Case {
        name: String,
        filter: ListFilter,
        expected_ids: Vec<i64>,
    }
    #[derive(Deserialize)]
    struct Fixture {
        rows: Vec<RequestSummary>,
        cases: Vec<Case>,
    }
    let f: Fixture = serde_json::from_str(&fixture_text("list-filter-cases.json")).unwrap();
    let mut rows = f.rows;
    rows.sort_by_key(|row| Reverse((row.ts, row.id)));
    for case in &f.cases {
        let ids: Vec<i64> = rows
            .iter()
            .filter(|row| case.filter.matches(row))
            .map(|row| row.id)
            .collect();
        assert_eq!(ids, case.expected_ids, "filter case: {}", case.name);
    }
    // All sentinel values / blank strings must be ignored.
    let blank = f
        .cases
        .iter()
        .find(|c| c.name.starts_with("blank q"))
        .unwrap();
    assert!(blank.filter.is_empty(), "blank/sentinel filter is empty");
    assert!(ListFilter::default().is_empty());
    // `unknown: false` adds no predicate (Lite checks `unknown == Some(true)`),
    // and Lite's `is_empty` treats that as an empty filter too.
    let unknown_false = ListFilter {
        unknown: Some(false),
        ..Default::default()
    };
    assert!(unknown_false.is_empty());
    assert_eq!(
        rows.iter().filter(|row| unknown_false.matches(row)).count(),
        rows.len()
    );
    // Default serialization skips all optional fields.
    assert_eq!(
        serde_json::to_value(ListFilter::default()).unwrap(),
        json!({})
    );
}

fn summary(id: i64, ts: i64, path: &str) -> RequestSummary {
    RequestSummary {
        id,
        ts,
        client_ip: Some("192.168.3.190".into()),
        source_type: "gateway".into(),
        peer_ip: Some("127.0.0.1".into()),
        device_id: Some("dev_0123456789abcdef0123456789abcdef".into()),
        connection_id: Some("conn".into()),
        identity_source: "wireguard_peer".into(),
        confidence: "confirmed".into(),
        scheme: "https".into(),
        method: "GET".into(),
        host: "example.com".into(),
        path: path.into(),
        status: Some(200),
        duration_ms: Some(1),
        app: None,
        app_source: None,
        content_type: Some("application/json".into()),
        resp_size: Some(42),
    }
}

#[test]
fn cursor_pagination_is_stable_under_live_inserts() {
    let mut rows: Vec<RequestSummary> = (0..25_i64)
        .map(|i| summary(i + 1, 1_000 + i / 3, &format!("/old-{i}")))
        .collect();
    rows.sort_by_key(|row| Reverse((row.ts, row.id)));

    let first = RequestPage::from_newest_first(&rows, 10, None);
    assert_eq!(first.items.len(), 10);
    assert_eq!(first.total, 25);
    let first_cursor = PageCursor::parse(first.next_cursor.as_deref().unwrap()).unwrap();
    let first_ids: Vec<i64> = first.items.iter().map(|row| row.id).collect();
    assert_eq!(first_cursor.ts, first.items[9].ts);
    assert_eq!(first_cursor.id, first.items[9].id);

    // Five new live rows are newer than the cursor and must neither shift nor
    // duplicate the older pages; total grows to 30 on every page.
    let mut all = rows.clone();
    for i in 0..5_i64 {
        all.push(summary(100 + i, 5_000 + i, &format!("/live-{i}")));
    }
    all.sort_by_key(|row| Reverse((row.ts, row.id)));
    assert_eq!(all.len(), 30);

    let mut loaded = first.items;
    let mut all_ids = first_ids;
    let mut cursor = Some(first_cursor);
    while let Some(next) = cursor {
        let page = RequestPage::from_newest_first(&all, 10, Some(next));
        assert_eq!(page.total, 30);
        assert!(page.items.iter().all(|row| row.path.starts_with("/old-")));
        for row in &page.items {
            assert!(
                !all_ids.contains(&row.id),
                "duplicate id {} across pages",
                row.id
            );
            all_ids.push(row.id);
        }
        loaded.extend(page.items);
        cursor = page
            .next_cursor
            .as_deref()
            .map(|raw| PageCursor::parse(raw).unwrap_or_else(|| panic!("invalid cursor {raw}")));
    }
    assert_eq!(loaded.len(), 25);
    assert_eq!(all_ids.len(), 25);
    assert!(loaded.iter().all(|row| row.path.starts_with("/old-")));
    assert_eq!(
        loaded
            .iter()
            .filter(|row| row.path.starts_with("/live-"))
            .count(),
        0
    );

    // Cursor parsing is exactly `ts:id`; extras/invalid values are rejected.
    let cursor = PageCursor { ts: 123, id: 9 };
    assert_eq!(cursor.encode(), "123:9");
    assert_eq!(PageCursor::parse(" 123:9 "), Some(cursor));
    for bad in ["", "123", "123:", ":9", "x:9", "1:2:3", "1:x"] {
        assert_eq!(PageCursor::parse(bad), None, "cursor {bad:?}");
    }
}

#[test]
fn request_page_limit_clamps_and_cursor_needs_a_next_row() {
    let rows: Vec<RequestSummary> = (0..3).rev().map(|i| summary(i + 1, 100 + i, "/")).collect();
    let zero = RequestPage::from_newest_first(&rows, 0, None);
    assert_eq!(zero.items.len(), 1, "limit 0 clamps to 1, not an error");
    assert_eq!(zero.total, 3);
    assert!(zero.next_cursor.is_some());
    let huge = RequestPage::from_newest_first(&rows, usize::MAX, None);
    assert_eq!(huge.items.len(), 3);
    assert!(huge.next_cursor.is_none());

    let many: Vec<RequestSummary> = (0..1001)
        .rev()
        .map(|i| summary(i + 1, 100 + i, "/"))
        .collect();
    let clamped = RequestPage::from_newest_first(&many, 5000, None);
    assert_eq!(clamped.items.len(), 1000, "limit clamps to 1000");
    assert_eq!(clamped.total, 1001);
    assert!(clamped.next_cursor.is_some());
}

fn sample_counters() -> TrafficCounters {
    TrafficCounters {
        http_captured: Some(3),
        https_captured: Some(4),
        dns_queries: Some(5),
        dns_relayed: Some(5),
        dns_direct: Some(0),
        dns_failures: Some(1),
        udp_direct: Some(0),
        udp_blocked: Some(2),
        quic_direct: Some(0),
        quic_blocked: Some(2),
        ipv6_dropped: Some(1),
        other_dropped: Some(0),
        rejected_packets: Some(1),
    }
}

#[test]
fn gateway_policy_and_counters_are_truthful() {
    // SingBox cannot sample truthful counters: none become zeroes.
    let sb = TrafficObservability::singbox(false);
    assert_eq!(sb.counters, TrafficCounters::default());
    assert_eq!(sb.counters_status, TrafficCountersStatus::Unknown);
    assert!(sb.counters.http_captured.is_none());
    assert_eq!(sb.policy.http, TrafficPathPolicy::captured());
    assert_eq!(sb.policy.quic, TrafficPathPolicy::direct());
    assert_eq!(sb.policy.ipv6, TrafficPathPolicy::unknown());
    let sb_blocked = TrafficObservability::singbox(true);
    assert_eq!(sb_blocked.policy.quic, TrafficPathPolicy::blocked());
    assert_eq!(
        sb_blocked.policy.quic.inspection,
        TrafficInspection::Uninspected
    );
    assert!(sb_blocked.counters.quic_blocked.is_none());
    assert!(sb.counters_summary().contains("status=unknown"));

    let counters = sample_counters();
    let wg = TrafficObservability::wireguard(counters.clone(), GatewayHealth::Running, 1_234);
    assert_eq!(wg.policy, TransportTrafficPolicy::wireguard());
    assert_eq!(wg.policy.quic, TrafficPathPolicy::blocked());
    assert_eq!(wg.policy.dns, TrafficPathPolicy::relay());
    assert_eq!(wg.counters, counters);
    assert_eq!(wg.counters_status, TrafficCountersStatus::Live);
    assert_eq!(wg.updated_at_ms, Some(1_234));
    assert_eq!(
        TrafficObservability::wireguard(counters.clone(), GatewayHealth::Stopped, 1_234)
            .counters_status,
        TrafficCountersStatus::Stale
    );
    assert_eq!(
        TrafficObservability::wireguard(counters.clone(), GatewayHealth::Starting, 1_234)
            .counters_status,
        TrafficCountersStatus::Unavailable
    );
    assert_eq!(
        TrafficObservability::wireguard(counters.clone(), GatewayHealth::Running, 0).updated_at_ms,
        None
    );

    let mut live = wg.clone();
    live.mark_stale_if_not_running(false, GatewayHealth::Running);
    assert_eq!(live.counters_status, TrafficCountersStatus::Stale);
    let mut unknown = TrafficObservability::singbox(false);
    unknown.mark_stale_if_not_running(false, GatewayHealth::Stale);
    assert_eq!(unknown.counters_status, TrafficCountersStatus::Unknown);

    // JSON preserves null (unknown) rather than fabricating numeric zeroes.
    let sb_json = serde_json::to_value(&sb).unwrap();
    assert_eq!(sb_json["counters"]["http_captured"], Value::Null);
    assert_eq!(sb_json["counters_status"], json!("unknown"));
    assert_eq!(sb_json["policy"]["quic"]["handling"], json!("direct"));
    let raw = serde_json::to_string(&TrafficCounters::default()).unwrap();
    assert!(raw.contains("\"http_captured\":null"));
    assert!(!raw.contains("\"http_captured\":0"));
}

fn wireguard_peer(last_handshake_at_ms: Option<i64>) -> PeerContext {
    PeerContext {
        transport: TransportId::WireGuard,
        transport_peer_id: Some("cHVibGljLWtleS1h".into()),
        tunnel_addr: Some("10.7.0.2".parse().unwrap()),
        source_ip: None,
        identity: PeerIdentity::TransportConfirmed,
        display_name: Some("Phone A".into()),
        last_handshake_at_ms,
        rx_bytes: 10,
        tx_bytes: 20,
        last_error: None,
    }
}

fn running_wireguard_snapshot() -> GatewaySnapshot {
    GatewaySnapshot {
        transport: TransportId::WireGuard,
        capabilities: TransportCapabilities::for_transport(TransportId::WireGuard),
        health: GatewayHealth::Running,
        policy: TrafficPolicy::new(true),
        traffic: TrafficObservability::wireguard(sample_counters(), GatewayHealth::Running, 2_000),
        flow_evidence: FlowEvidenceSummary::default(),
        flow_capture_error: None,
        peers: vec![
            wireguard_peer(Some(199_000)),
            wireguard_peer(Some(20_000)),
            wireguard_peer(Some(19_999)),
            wireguard_peer(None),
        ],
        lifecycle: Some(GatewayLifecycleSnapshot {
            instance_id: "gw-1".into(),
            supervisor_pid: 42,
            child_pid: Some(43),
            started_at: 1_000,
            last_heartbeat_at: 2_000,
            exit_code: None,
            exit_signal: None,
            exit_reason: None,
        }),
        recovery: GatewayRecoverySnapshot {
            status: "not_needed".into(),
            errors: Vec::new(),
        },
    }
}

#[test]
fn gateway_view_projects_policy_counters_peers_and_timeline() {
    let now = 200_000;
    let snapshot = running_wireguard_snapshot();
    assert!(
        peer_is_online(true, GatewayHealth::Running, Some(now - 180_000), now),
        "180 s old handshake is inclusive"
    );
    assert!(!peer_is_online(
        true,
        GatewayHealth::Running,
        Some(now - 180_001),
        now
    ));
    assert!(!peer_is_online(
        false,
        GatewayHealth::Running,
        Some(now),
        now
    ));
    assert!(!peer_is_online(true, GatewayHealth::Stale, Some(now), now));
    assert!(!peer_is_online(true, GatewayHealth::Running, None, now));

    let status = GatewayUiStatus::from_snapshot(
        "wireguard_daemon",
        &snapshot,
        Some("UDP 127.0.0.1:51820".into()),
        Some(2_000),
        Some("degraded".into()),
        now,
        true,
    );
    assert!(status.supported && status.available);
    assert_eq!(status.source, "wireguard_daemon");
    assert_eq!(status.transport.as_deref(), Some("wireguard"));
    assert_eq!(status.health, "running");
    assert!(status.requested_policy.block_quic);
    let traffic = status.traffic.as_ref().unwrap();
    assert_eq!(traffic.counters_status, "live");
    assert_eq!(traffic.counters.http_captured, Some(3));
    assert_eq!(traffic.policy.quic.handling, "blocked");
    assert_eq!(traffic.policy.dns.handling, "relay");
    assert_eq!(traffic.policy.http.inspection, "inspected");
    assert_eq!(traffic.updated_at_ms, Some(2_000));
    assert_eq!(status.peers.len(), 4);
    assert_eq!(status.peers[0].identity, "confirmed");
    assert_eq!(status.peers[0].transport, "wireguard");
    assert!(status.peers[0].online);
    assert!(status.peers[1].online);
    assert!(!status.peers[2].online);
    assert!(!status.peers[3].online);
    assert_eq!(status.peers[0].tunnel_addr.as_deref(), Some("10.7.0.2"));
    assert_eq!(status.peer_online_window_ms, 180_000);
    let lifecycle = status.lifecycle.as_ref().unwrap();
    assert_eq!(lifecycle.started_at_ms, 1_000);
    assert_eq!(lifecycle.last_heartbeat_at_ms, 2_000);
    assert_eq!(status.state_updated_at_ms, Some(2_000));
    assert_eq!(status.recovery.status, "not_needed");
    assert_eq!(status.error.as_deref(), Some("degraded"));
    // newest first, error and state share at_ms=2000, handshakes included
    assert!(status.timeline.windows(2).all(|w| w[0].at_ms >= w[1].at_ms));
    for kind in [
        "instance_started",
        "state_updated",
        "counters_updated",
        "peer_handshake",
        "error",
    ] {
        assert!(
            status.timeline.iter().any(|e| e.kind == kind),
            "missing {kind}"
        );
    }
    assert!(status
        .timeline
        .iter()
        .any(|e| e.detail == "WireGuard handshake: Phone A"));
    assert_eq!(
        status
            .timeline
            .iter()
            .filter(|e| e.kind == "peer_handshake")
            .count(),
        3
    );

    // Dead runtime: health becomes stale, live counters downgrade, peers offline.
    let mut dead = running_wireguard_snapshot();
    normalize_snapshot_freshness(&mut dead, false);
    assert_eq!(dead.health, GatewayHealth::Stale);
    assert_eq!(dead.traffic.counters_status, TrafficCountersStatus::Stale);
    let dead_view = GatewayUiStatus::from_snapshot(
        "wireguard_daemon",
        &dead,
        None,
        Some(2_000),
        None,
        now,
        false,
    );
    assert_eq!(dead_view.health, "stale");
    assert_eq!(dead_view.traffic.as_ref().unwrap().counters_status, "stale");
    assert!(dead_view.peers.iter().all(|p| !p.online));
    assert_eq!(
        wireguard_health_for_view(false, "running"),
        GatewayHealth::Stale
    );
    assert_eq!(
        wireguard_health_for_view(true, "garbage"),
        GatewayHealth::Unknown
    );
}

#[test]
fn gateway_flow_evidence_view_is_aggregate_only_and_never_claims_plaintext() {
    let now = 200_000;
    let mut snapshot = running_wireguard_snapshot();
    snapshot.flow_evidence = FlowEvidenceSummary {
        counters: {
            let mut counters = FlowEvidenceCounters {
                l3_packets: Some(3),
                l3_bytes: Some(180),
                l4_flows: Some(1),
                l4_packets: Some(2),
                l4_bytes: Some(160),
                ..FlowEvidenceCounters::default()
            };
            counters.per_class.insert(
                FlowClass::Ipv4Tcp443,
                FlowClassCounter {
                    packets: Some(2),
                    bytes: Some(160),
                },
            );
            counters
        },
        freshness: EvidenceFreshness::Live,
        updated_at_ms: Some(2_500),
    };
    snapshot.flow_capture_error = Some("pcap read failed: example".into());

    // The summary drops every per-flow record by construction.
    let with_record = FlowEvidenceSnapshot {
        records: vec![FlowRecord {
            layer: EvidenceLayer::L4Flow,
            tuple: FlowTuple {
                ip_version: IpVersion::Ipv4,
                protocol: IpProtocol::Tcp,
                source_ip: Some("192.0.2.10".parse().unwrap()),
                source_port: Some(40_000),
                destination_ip: Some("198.51.100.10".parse().unwrap()),
                destination_port: Some(443),
            },
            ..FlowRecord::default()
        }],
        counters: snapshot.flow_evidence.counters.clone(),
        freshness: EvidenceFreshness::Live,
        updated_at_ms: Some(2_500),
    };
    let summary = FlowEvidenceSummary::from_snapshot(&with_record);
    assert_eq!(summary.counters.l3_packets, Some(3));
    let summary_json = serde_json::to_string(&summary).unwrap();
    assert!(!summary_json.contains("records"));
    assert!(!summary_json.contains("192.0.2.10"));
    assert!(!summary_json.contains("source_port"));
    assert!(!summary_json.contains("payload"));

    let status = GatewayUiStatus::from_snapshot(
        "wireguard_daemon",
        &snapshot,
        None,
        Some(2_000),
        None,
        now,
        true,
    );
    let flow = &status.flow_evidence;
    assert_eq!(flow.freshness, "live");
    assert_eq!(flow.counters.l3_packets, Some(3));
    assert_eq!(flow.counters.l3_bytes, Some(180));
    assert_eq!(flow.counters.l4_flows, Some(1));
    assert_eq!(flow.counters.l4_packets, Some(2));
    assert_eq!(flow.counters.l4_bytes, Some(160));
    assert_eq!(
        flow.counters
            .per_class
            .get(&FlowClass::Ipv4Tcp443)
            .and_then(|counter| counter.packets),
        Some(2)
    );
    assert_eq!(flow.updated_at_ms, Some(2_500));
    assert_eq!(
        flow.capture_error.as_deref(),
        Some("pcap read failed: example")
    );
    assert_eq!(flow.scope, FLOW_EVIDENCE_SCOPE);
    assert!(!flow.application_plaintext);
    let value = serde_json::to_value(&status).unwrap();
    let flow_object = value["flow_evidence"].as_object().unwrap();
    for forbidden in [
        "records",
        "tuple",
        "source_ip",
        "destination_ip",
        "source_port",
        "destination_port",
        "payload",
    ] {
        assert!(
            !flow_object.contains_key(forbidden),
            "flow view leaked {forbidden}"
        );
    }
    assert_eq!(flow_object["application_plaintext"], json!(false));
    assert_eq!(flow_object["scope"], json!("l3_l4_metadata_only"));
    let flow_json = serde_json::to_string(flow).unwrap();
    assert!(!flow_json.contains("192.0.2.10"));
    assert!(!flow_json.contains("payload"));

    // A dead runtime must not leave live flow evidence in the UI projection.
    let mut dead = snapshot.clone();
    normalize_snapshot_freshness(&mut dead, false);
    assert_eq!(dead.flow_evidence.freshness, EvidenceFreshness::Stale);
    let dead_view = GatewayUiStatus::from_snapshot(
        "wireguard_daemon",
        &dead,
        None,
        Some(2_000),
        None,
        now,
        false,
    );
    assert_eq!(dead_view.flow_evidence.freshness, "stale");
    let live_but_dead = GatewayUiStatus::from_snapshot(
        "wireguard_daemon",
        &snapshot,
        None,
        Some(2_000),
        None,
        now,
        false,
    );
    assert_eq!(live_but_dead.flow_evidence.freshness, "stale");

    // Legacy `/api/gateway/status` JSON without the field is unknown, not zero.
    let mut legacy = serde_json::to_value(&status).unwrap();
    legacy.as_object_mut().unwrap().remove("flow_evidence");
    let parsed: GatewayUiStatus = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.flow_evidence, GatewayFlowEvidenceView::default());
    assert_eq!(parsed.flow_evidence.freshness, "unknown");
    assert!(parsed.flow_evidence.counters.l3_packets.is_none());
    assert!(parsed.flow_evidence.counters.l4_flows.is_none());
    assert!(!parsed.flow_evidence.application_plaintext);
}

#[test]
fn live_event_envelope_roundtrips_and_filters_like_lite_sse() {
    let page: RequestPage = roundtrip(&fixture("lite-api-requests-page.json"));
    let request = page.items[0].clone();
    let event = EventEnvelope::Request {
        request: Box::new(request.clone()),
    };
    let value = serde_json::to_value(&event).unwrap();
    assert_eq!(value, json!({"type": "request", "request": request}));
    let back: EventEnvelope = serde_json::from_value(value).unwrap();
    assert_eq!(back, event);
    assert!(event.passes_filter(&ListFilter::default()));
    assert!(event.passes_filter(&ListFilter {
        host: Some("127.0.0.1".into()),
        ..Default::default()
    }));
    assert!(!event.passes_filter(&ListFilter {
        host: Some("example.com".into()),
        ..Default::default()
    }));

    let ws = EventEnvelope::Ws {
        host: "example.com".into(),
    };
    assert_eq!(
        serde_json::to_value(&ws).unwrap(),
        json!({"type": "ws", "host": "example.com"})
    );
    // WebSocket notifications are not request rows and always pass through.
    let impossible_filter = ListFilter {
        q: Some("no-such-row".into()),
        ..Default::default()
    };
    assert!(ws.passes_filter(&impossible_filter));
}

#[test]
fn query_and_command_contract_maps_to_existing_lite_routes_and_limits() {
    let query = Query::list_requests(ListFilter::default());
    assert_eq!(query.web_route(), "GET /api/requests");
    assert_eq!(query.page_limit(), Some(DEFAULT_REQUEST_PAGE_LIMIT));
    assert_eq!(DEFAULT_REQUEST_PAGE_LIMIT, 200);
    assert_eq!(
        Query::ListRequests {
            filter: ListFilter::default(),
            limit: 0,
            cursor: None
        }
        .page_limit(),
        Some(1)
    );
    assert_eq!(
        Query::ListRequests {
            filter: ListFilter::default(),
            limit: 5000,
            cursor: None
        }
        .page_limit(),
        Some(MAX_REQUEST_PAGE_LIMIT)
    );
    assert_eq!(
        Query::WsFrames {
            host: "h".into(),
            limit: 0
        }
        .page_limit(),
        Some(1)
    );
    assert_eq!(
        Query::WsFrames {
            host: "h".into(),
            limit: 9999
        }
        .page_limit(),
        Some(2000)
    );
    assert_eq!(Query::Setup.web_route(), "GET /api/setup");
    assert_eq!(
        Query::RequestDetail { id: 7 }.web_route(),
        "GET /api/requests/{id}"
    );
    assert_eq!(Query::Sources.web_route(), "GET /api/devices");
    assert_eq!(Query::ListDevices.web_route(), "GET /api/registry/devices");
    assert_eq!(
        Query::Device {
            device_id: "dev_1".into()
        }
        .web_route(),
        "GET /api/registry/devices/{id}"
    );
    assert_eq!(Query::GatewayStatus.web_route(), "GET /api/gateway/status");
    assert_eq!(Query::WsHosts.web_route(), "GET /api/ws/hosts");
    assert_eq!(Query::TlsHosts.web_route(), "GET /api/tls/hosts");
    assert_eq!(Query::Setup.page_limit(), None);
    assert_eq!(Query::Sources.page_limit(), None);

    assert_eq!(Command::ClearCaptures.web_route(), "POST /api/clear");
    assert_eq!(
        Command::RenameDevice {
            device_id: "dev_1".into(),
            display_name: "Phone".into(),
            notes: None
        }
        .web_route(),
        "POST /api/registry/devices/{id}/rename"
    );
    assert_eq!(
        Command::RevokeDevice {
            device_id: "dev_1".into()
        }
        .web_route(),
        "POST /api/registry/devices/{id}/revoke"
    );
    assert_eq!(
        Command::DeleteDevice {
            device_id: "dev_1".into()
        }
        .web_route(),
        "POST /api/registry/devices/{id}/delete"
    );

    let deleted = DeleteDeviceResponse {
        deleted: true,
        device_id: "dev_1".into(),
    };
    let outcome = CommandResult::DeviceDeleted(deleted.clone());
    assert_eq!(outcome, CommandResult::DeviceDeleted(deleted));
    assert_eq!(
        CommandResult::CapturesCleared,
        CommandResult::CapturesCleared
    );
    assert_eq!(CLEAR_CAPTURES_STATUS, 204);
    assert_eq!(RULES_UPDATED_BODY, "rules updated");
}

#[test]
fn small_api_dtos_match_lite_field_names_and_headers() {
    let rename: RenameDeviceRequest =
        serde_json::from_str(r#"{"display_name":"Phone A"}"#).unwrap();
    assert_eq!(rename.display_name, "Phone A");
    assert!(rename.notes.is_none());
    let rename: RenameDeviceRequest =
        serde_json::from_str(r#"{"display_name":"Phone A","notes":"lab"}"#).unwrap();
    assert_eq!(rename.notes.as_deref(), Some("lab"));

    let deleted = DeleteDeviceResponse {
        deleted: true,
        device_id: "dev_1".into(),
    };
    assert_eq!(
        serde_json::to_value(&deleted).unwrap(),
        json!({"deleted": true, "device_id": "dev_1"})
    );
    let ca = CaCertificate {
        pem: "-----BEGIN CERTIFICATE-----\n".into(),
    };
    assert_eq!(
        serde_json::to_value(&ca).unwrap()["pem"],
        json!("-----BEGIN CERTIFICATE-----\n")
    );
    assert_eq!(
        CA_CERT_CONTENT_TYPE,
        "application/x-x509-ca-cert; charset=utf-8"
    );
    assert_eq!(
        CA_CERT_CONTENT_DISPOSITION,
        "attachment; filename=\"proxybot-ca.crt\""
    );
    let rules: RulesDocument = serde_json::from_str(
        r#"{"apps":[{"app":"WeChat","domains":["weixin.qq.com"]},{"app":"Empty"}]}"#,
    )
    .unwrap();
    assert_eq!(rules.apps.len(), 2);
    assert_eq!(rules.apps[0].domains, vec!["weixin.qq.com".to_string()]);
    assert!(rules.apps[1].domains.is_empty());
}

#[test]
fn body_view_omits_absent_optional_fields_and_keeps_hex_preview() {
    let plain = BodyView {
        encoding: "utf8".into(),
        text: "hello".into(),
        size: 5,
        truncated: false,
        note: None,
        preview_hex: None,
    };
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        json!({"encoding": "utf8", "text": "hello", "size": 5, "truncated": false})
    );
    let binary = BodyView {
        encoding: "base64".into(),
        text: "AAEC".into(),
        size: 3,
        truncated: true,
        note: Some("binary".into()),
        preview_hex: Some("00000000  00 01 02 ".into()),
    };
    let value = serde_json::to_value(&binary).unwrap();
    assert_eq!(value["note"], json!("binary"));
    assert_eq!(value["preview_hex"], json!("00000000  00 01 02 "));
    let back: BodyView = serde_json::from_value(value).unwrap();
    assert_eq!(back, binary);
}

#[test]
fn ws_and_tls_observability_dto_shapes_and_limits() {
    assert_eq!(ws_frame_limit(None), DEFAULT_WS_FRAME_LIMIT);
    assert_eq!(DEFAULT_WS_FRAME_LIMIT, 500);
    assert_eq!(ws_frame_limit(Some(0)), MIN_WS_FRAME_LIMIT);
    assert_eq!(ws_frame_limit(Some(1)), 1);
    assert_eq!(ws_frame_limit(Some(2000)), MAX_WS_FRAME_LIMIT);
    assert_eq!(ws_frame_limit(Some(9999)), MAX_WS_FRAME_LIMIT);

    let record = WsFrameRecord {
        id: 9,
        ts: 1_000,
        host: "example.com".into(),
        client_ip: Some("192.168.3.190".into()),
        direction: "c2s".into(),
        opcode: 1,
        size: 5,
        encoding: "utf8".into(),
        payload: "hello".into(),
        truncated: false,
    };
    let value = serde_json::to_value(&record).unwrap();
    assert_eq!(value["direction"], "c2s");
    assert_eq!(value["opcode"], 1);
    let back: WsFrameRecord = serde_json::from_value(value).unwrap();
    assert_eq!(back, record);
    let host = WsHost {
        host: "example.com".into(),
        frames: 1,
        last_ts: 1_000,
    };
    let back: WsHost = serde_json::from_value(serde_json::to_value(&host).unwrap()).unwrap();
    assert_eq!(back, host);
    let tls = TlsHost {
        host: "example.com".into(),
        attempts: 2,
        last_ts: 1_000,
        passthrough: true,
    };
    let value = serde_json::to_value(&tls).unwrap();
    assert_eq!(value["passthrough"], true);
    let back: TlsHost = serde_json::from_value(value).unwrap();
    assert_eq!(back, tls);
    assert_eq!(MAX_OBSERVABILITY_ROWS, 20_000);
    assert_eq!(TLS_HOSTS_LIMIT, 500);
}

#[test]
fn rules_classify_uses_longest_domain_suffix_like_lite() {
    let rules = RulesDocument {
        apps: vec![
            AppRule {
                app: "Generic".into(),
                domains: vec!["qq.com".into()],
            },
            AppRule {
                app: "WeChat".into(),
                domains: vec!["weixin.qq.com".into(), "*.mail.qq.com".into()],
            },
            AppRule {
                app: "Empty".into(),
                domains: vec![],
            },
        ],
    };
    assert_eq!(rules.classify("qq.com"), Some(("Generic".into(), "rule")));
    assert_eq!(rules.classify("a.qq.com"), Some(("Generic".into(), "rule")));
    assert_eq!(
        rules.classify("x.mail.qq.com"),
        Some(("WeChat".into(), "rule"))
    );
    assert_eq!(
        rules.classify("WEIXIN.QQ.COM."),
        Some(("WeChat".into(), "rule"))
    );
    assert_eq!(rules.classify("notqq.com"), None);
    assert_eq!(rules.classify(""), None);
}

#[test]
fn schema_and_version_boundary_matches_the_lite_sqlite_baseline() {
    let schema = fixture("lite-sqlite-schema.json");
    assert_eq!(
        schema["sqlite_user_version"],
        json!(LITE_SQLITE_USER_VERSION)
    );
    assert_eq!(LITE_SQLITE_USER_VERSION, 0);
    assert_eq!(CORE_SCHEMA_VERSION, 1);
    assert_eq!(CONTRACT_VERSION.core_schema, CORE_SCHEMA_VERSION);
    assert_eq!(
        CONTRACT_VERSION.lite_sqlite_user_version,
        LITE_SQLITE_USER_VERSION
    );
    let tables = schema["tables"].as_array().unwrap();
    assert_eq!(tables.len(), LITE_SCHEMA_TABLES.len());
    for (declared, actual) in LITE_SCHEMA_TABLES.iter().zip(tables) {
        assert_eq!(actual["name"], json!(declared.0));
        assert_eq!(
            actual["columns"],
            json!(declared.1),
            "columns of {}",
            declared.0
        );
        assert!(is_known_lite_table(declared.0));
    }
    assert!(!is_known_lite_table("not_a_table"));
    assert!(lite_table_columns("requests")
        .unwrap()
        .contains(&"req_body_state"));
    assert_eq!(
        REQ_BODY_STATES,
        &["none", "complete", "truncated", "unavailable", "unknown"]
    );
}
