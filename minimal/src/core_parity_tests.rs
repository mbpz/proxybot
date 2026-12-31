//! PB2-D1a-R (MIN-46) test-only differential harness: feed the same input to
//! the Lite implementation and `proxybot_core` and compare the results.
//!
//! This module is compiled only under `#[cfg(test)]`; `proxybot-core` is a
//! dev-dependency and never enters the release dependency graph.

use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use proxybot_core as core;

use crate::store::{Captured, ListFilter as LiteListFilter, Store};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-core-parity-{label}-{}-{}.sqlite",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        Self { path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}

/// Serialize the Lite value, deserialize it into the core type, reserialize and
/// require byte-identical JSON (field name, field order, null/skip behavior).
fn json_parity<M, C>(minimal: &M, label: &str) -> C
where
    M: Serialize,
    C: DeserializeOwned + Serialize,
{
    let minimal_text = serde_json::to_string(minimal).expect("serialize minimal value");
    let minimal_value: Value = serde_json::from_str(&minimal_text).expect("minimal JSON is valid");
    let converted: C = serde_json::from_value(minimal_value.clone()).unwrap_or_else(|error| {
        panic!("{label}: minimal JSON must deserialize into core: {error}")
    });
    let core_text = serde_json::to_string(&converted).expect("serialize core value");
    assert_eq!(
        core_text, minimal_text,
        "{label}: core JSON differs in field set/order from Lite"
    );
    assert_eq!(
        serde_json::to_value(&converted).expect("core JSON value"),
        minimal_value,
        "{label}: core JSON values differ from Lite"
    );
    converted
}

#[test]
fn setup_info_field_set_and_order_match_lite() {
    let setup = crate::web::SetupInfo {
        platform: "macos".into(),
        data_dir: "/tmp/pb2-parity".into(),
        passthrough_path: "/tmp/pb2-parity/rules/passthrough.txt".into(),
        gateway_supported: true,
        lan_ip: "192.168.1.10".into(),
        quic_policy: "direct".into(),
        proxy_port: 8088,
        transparent_port: 8089,
        web_port: 8899,
        ca_port: 8090,
        ca_url: "http://192.168.1.10:8090/ca.crt".into(),
        ca_page_url: "http://192.168.1.10:8090/".into(),
        gateway_active: false,
    };
    let core_setup: core::SetupInfo = json_parity(&setup, "SetupInfo");
    assert_eq!(core_setup.proxy_port, 8088);
    assert_eq!(core_setup.ca_url, setup.ca_url);
}

fn captured_from_core(row: &core::RequestSummary) -> Captured {
    Captured {
        ts_ms: row.ts,
        client_ip: row.client_ip.clone(),
        source_type: row.source_type.clone(),
        peer_ip: row.peer_ip.clone(),
        device_id: row.device_id.clone(),
        connection_id: row.connection_id.clone(),
        identity_source: row.identity_source.clone(),
        confidence: row.confidence.clone(),
        scheme: row.scheme.clone(),
        method: row.method.clone(),
        host: row.host.clone(),
        path: row.path.clone(),
        status: row.status,
        duration_ms: row.duration_ms,
        app: row.app.clone(),
        app_source: row.app_source.clone(),
        req_headers: Vec::new(),
        req_body: None,
        req_truncated: false,
        req_body_state: "none".into(),
        resp_headers: Vec::new(),
        resp_body: None,
        resp_truncated: false,
        content_type: row.content_type.clone(),
        error: None,
    }
}

fn core_summary(id: i64, ts: i64, path: &str) -> core::RequestSummary {
    core::RequestSummary {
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
        resp_size: None,
    }
}

#[derive(serde::Deserialize)]
struct FilterCase {
    name: String,
    filter: Value,
    expected_ids: Vec<i64>,
}

#[derive(serde::Deserialize)]
struct FilterFixture {
    rows: Vec<core::RequestSummary>,
    cases: Vec<FilterCase>,
}

const FILTER_FIXTURE: &str =
    include_str!("../../crates/proxybot-core/tests/fixtures/list-filter-cases.json");

#[test]
fn list_filter_sql_live_and_core_predicates_agree_on_all_fixture_cases() {
    let fixture: FilterFixture = serde_json::from_str(FILTER_FIXTURE).expect("filter fixture");
    let db = TempDb::new("filters");
    let store = Store::open(&db.path).expect("open store");
    let mut lite_summaries = Vec::new();
    for row in &fixture.rows {
        lite_summaries.push(store.insert(&captured_from_core(row)).expect("insert row"));
    }
    // The fixture's ids/ts order must be reproduced by insertion order.
    let mut core_rows: Vec<core::RequestSummary> = Vec::new();
    for (row, lite) in fixture.rows.iter().zip(&lite_summaries) {
        assert_eq!(row.id, lite.id, "fixture id vs insertion id");
        // Round-trip the real Lite summary through JSON into the core DTO.
        let converted: core::RequestSummary = json_parity(lite, "RequestSummary");
        core_rows.push(converted);
        assert_eq!(row, &core_rows[core_rows.len() - 1]);
    }
    core_rows.sort_by_key(|row| Reverse((row.ts, row.id)));

    for case in &fixture.cases {
        let lite_filter: LiteListFilter =
            serde_json::from_value(case.filter.clone()).expect("filter into Lite");
        let core_filter: core::ListFilter =
            serde_json::from_value(case.filter.clone()).expect("filter into core");
        assert_eq!(
            json_parity::<_, core::ListFilter>(&lite_filter, "ListFilter"),
            core_filter,
            "ListFilter JSON field order drift: {}",
            case.name
        );
        assert_eq!(
            lite_filter.is_empty(),
            core_filter.is_empty(),
            "is_empty drift: {}",
            case.name
        );

        // SQL authority: Lite's WHERE clause over a real SQLite Store.
        let lite_page = store
            .list_page(&lite_filter, 100, None)
            .expect("lite list_page");
        let lite_ids: Vec<i64> = lite_page.items.iter().map(|row| row.id).collect();
        // Lite's live-stream predicate (the SSE stream sees rows in arrival order;
        // compare as a set, while SQL/core page output is newest-first).
        let mut live_ids: Vec<i64> = lite_summaries
            .iter()
            .filter(|row| lite_filter.matches(row))
            .map(|row| row.id)
            .collect();
        live_ids.sort_unstable_by_key(|id| {
            let row = lite_summaries.iter().find(|row| row.id == *id).unwrap();
            Reverse((row.ts, row.id))
        });
        // Core's pure predicate, ordered by core's pure page helper.
        let core_filtered: Vec<core::RequestSummary> = core_rows
            .iter()
            .filter(|row| core_filter.matches(row))
            .cloned()
            .collect();
        let core_page = core::RequestPage::from_newest_first(&core_filtered, 100, None);
        let core_ids: Vec<i64> = core_page.items.iter().map(|row| row.id).collect();

        assert_eq!(lite_ids, case.expected_ids, "SQL vs fixture: {}", case.name);
        assert_eq!(
            live_ids, case.expected_ids,
            "Lite live vs fixture: {}",
            case.name
        );
        assert_eq!(
            core_ids, case.expected_ids,
            "core vs fixture: {}",
            case.name
        );
        assert_eq!(core_page.total, lite_page.total, "total: {}", case.name);
        assert_eq!(
            core_page.next_cursor, lite_page.next_cursor,
            "cursor: {}",
            case.name
        );
        assert!(core_page.items.iter().all(|row| core_filter.matches(row)));
    }
}

#[test]
fn cursor_pagination_limit_and_json_order_match_lite_sql() {
    let db = TempDb::new("pages");
    let store = Store::open(&db.path).expect("open store");
    let lite_filter = LiteListFilter {
        host: Some("example.com".into()),
        ..Default::default()
    };

    for i in 0..25_i64 {
        store
            .insert(&captured_from_core(&core_summary(
                i + 1,
                1_000 + i / 3,
                &format!("/old-{i}"),
            )))
            .expect("insert old row");
    }

    let all_lite = store.list_page(&lite_filter, 1000, None).expect("all rows");
    let lite_rows: Vec<core::RequestSummary> = all_lite
        .items
        .iter()
        .map(|row| json_parity(row, "RequestSummary"))
        .collect();
    assert_eq!(lite_rows.len(), 25);

    let lite_first = store.list_page(&lite_filter, 10, None).expect("first page");
    let lite_first_core: core::RequestPage = json_parity(&lite_first, "RequestPage");
    let core_first = core::RequestPage::from_newest_first(&lite_rows, 10, None);
    assert_eq!(core_first, lite_first_core, "first page parity");
    assert_eq!(core_first.items.len(), 10);
    assert_eq!(core_first.total, 25);
    assert!(core_first.next_cursor.is_some());

    // Same limit edge cases against the real SQL: 0 clamps to 1; very large is fine.
    for limit in [0usize, 1, 10, 25, 1000, usize::MAX] {
        let lite_page = store
            .list_page(&lite_filter, limit, None)
            .expect("limit page");
        let lite_page_core: core::RequestPage = json_parity(&lite_page, "RequestPage");
        let core_page = core::RequestPage::from_newest_first(&lite_rows, limit, None);
        assert_eq!(core_page, lite_page_core, "limit {limit} parity");
    }

    // Live inserts newer than the cursor must not shift or duplicate old pages.
    for i in 0..5_i64 {
        store
            .insert(&captured_from_core(&core_summary(
                100 + i,
                5_000 + i,
                &format!("/live-{i}"),
            )))
            .expect("insert live row");
    }
    let all_lite = store
        .list_page(&lite_filter, 1000, None)
        .expect("all rows after live");
    let lite_rows: Vec<core::RequestSummary> = all_lite
        .items
        .iter()
        .map(|row| json_parity(row, "RequestSummary"))
        .collect();
    assert_eq!(lite_rows.len(), 30);
    let lite_first = store
        .list_page(&lite_filter, 10, None)
        .expect("first page after live");
    let core_first = core::RequestPage::from_newest_first(&lite_rows, 10, None);
    assert_eq!(
        core_first,
        json_parity::<_, core::RequestPage>(&lite_first, "RequestPage")
    );
    assert!(core_first
        .items
        .iter()
        .take(5)
        .all(|row| row.path.starts_with("/live-")));
    assert!(core_first
        .items
        .iter()
        .skip(5)
        .all(|row| row.path.starts_with("/old-")));
    assert_eq!(core_first.total, 30);

    for raw in ["", "123", "123:", ":9", "x:9", "1:2:3", "1:x", " 123:9 "] {
        assert_eq!(
            core::PageCursor::parse(raw).map(|c| c.encode()),
            crate::store::PageCursor::parse(raw).map(|c| c.encode()),
            "PageCursor parse parity for {raw:?}"
        );
    }

    let mut cursor = core_first.next_cursor.clone();
    let mut loaded = core_first.items.clone();
    let mut all_ids: Vec<i64> = loaded.iter().map(|row| row.id).collect();
    while let Some(raw) = cursor {
        let core_cursor = core::PageCursor::parse(&raw).expect("core cursor parse");
        let lite_cursor = crate::store::PageCursor::parse(&raw).expect("lite cursor parse");
        let core_page = core::RequestPage::from_newest_first(&lite_rows, 10, Some(core_cursor));
        let lite_page = store
            .list_page(&lite_filter, 10, Some(lite_cursor))
            .expect("lite page");
        let lite_page_core: core::RequestPage = json_parity(&lite_page, "RequestPage");
        assert_eq!(core_page, lite_page_core, "cursor page parity");
        assert_eq!(core_page.total, 30);
        assert!(core_page
            .items
            .iter()
            .all(|row| row.path.starts_with("/old-")));
        for row in &core_page.items {
            assert!(
                !all_ids.contains(&row.id),
                "duplicate id {} across pages",
                row.id
            );
            all_ids.push(row.id);
        }
        loaded.extend(core_page.items);
        cursor = core_page.next_cursor;
    }
    assert_eq!(loaded.len(), 30, "5 live + 25 old rows reachable once each");
    assert_eq!(
        loaded
            .iter()
            .filter(|row| row.path.starts_with("/old-"))
            .count(),
        25
    );
    assert_eq!(
        loaded
            .iter()
            .filter(|row| row.path.starts_with("/live-"))
            .count(),
        5
    );
    let mut unique = all_ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 30, "no duplicates across all pages");
}

#[test]
fn request_detail_including_body_and_headers_matches_lite_json() {
    let db = TempDb::new("detail");
    let store = Store::open(&db.path).expect("open store");
    let captured = Captured {
        ts_ms: 1_000,
        client_ip: Some("192.168.3.190".into()),
        source_type: "gateway".into(),
        peer_ip: Some("127.0.0.1".into()),
        device_id: Some("dev_0123456789abcdef0123456789abcdef".into()),
        connection_id: Some("conn".into()),
        identity_source: "wireguard_peer".into(),
        confidence: "confirmed".into(),
        scheme: "https".into(),
        method: "POST".into(),
        host: "example.com".into(),
        path: "/api/users".into(),
        status: Some(200),
        duration_ms: Some(12),
        app: Some("WeChat".into()),
        app_source: Some("rule".into()),
        req_headers: vec![("content-type".into(), "application/json".into())],
        req_body: Some(b"{\"a\":1}".to_vec()),
        req_truncated: false,
        req_body_state: "complete".into(),
        resp_headers: vec![("server".into(), "proxybot".into())],
        resp_body: Some(b"hello".to_vec()),
        resp_truncated: false,
        content_type: Some("application/json".into()),
        error: None,
    };
    let summary = store.insert(&captured).expect("insert");
    let detail = store
        .detail(summary.id)
        .expect("detail query")
        .expect("detail exists");
    let core_detail: core::RequestDetail = json_parity(&detail, "RequestDetail");
    assert_eq!(core_detail.req_body_state, "complete");
    assert_eq!(core_detail.req_headers.len(), 1);
    let body = core_detail.req_body.as_ref().expect("request body");
    assert_eq!(body.encoding, "utf8");
    assert_eq!(body.text, "{\"a\":1}");
    assert_eq!(body.size, 7);
    assert!(core_detail.resp_body.is_some());
    let summary_core: core::RequestSummary = json_parity(&summary, "RequestSummary");
    assert_eq!(summary_core.id, core_detail.summary.id);
}

#[test]
fn device_identity_keys_records_and_validations_match_lite() {
    use crate::device_registry::{DeviceResolution, DeviceStatus, DeviceTransport};
    use crate::gateway_handoff::{HandoffPeer, HandoffSigner};

    let db = TempDb::new("devices");
    let store = Store::open(&db.path).expect("open store");
    let registry = store.device_registry();
    let now = 1_800_000_000_000_i64;
    let signer =
        HandoffSigner::generate_instance_lifetime("gw-1", 10, "en0/net-a").expect("signer");

    // confirmed: keyed only by the WireGuard public key.
    let verified = signer
        .issue_verified(
            HandoffPeer::wireguard_peer(
                "public-key-a",
                "10.7.0.2".parse().unwrap(),
                Some("Phone A".into()),
            ),
            now,
        )
        .expect("verified WG handoff");
    let confirmed = match registry
        .observe_verified(&verified, now)
        .expect("observe WG")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected confirmed active device, got {other:?}"),
    };
    assert_eq!(confirmed.transport, DeviceTransport::WireGuard);
    assert_eq!(confirmed.identity_source, "wireguard_peer");
    assert_eq!(confirmed.confidence, "confirmed");
    let core_confirmed: core::DeviceRecord = json_parity(&confirmed, "DeviceRecord confirmed");
    assert_eq!(
        core_confirmed.identity_source_typed(),
        Some(core::IdentitySource::WireGuardPeer)
    );
    assert_eq!(
        core_confirmed.confidence_typed(),
        Some(core::Confidence::Confirmed)
    );
    assert_eq!(core_confirmed.transport, core::DeviceTransport::WireGuard);
    let conn = rusqlite::Connection::open(&db.path).expect("open raw sqlite");
    let identity_key: String = conn
        .query_row(
            "SELECT identity_key FROM devices WHERE device_id = ?1",
            [&confirmed.device_id],
            |row| row.get(0),
        )
        .expect("identity_key query");
    assert_eq!(identity_key, core::wireguard_identity_key("public-key-a"));
    assert_ne!(identity_key, core::wireguard_identity_key("public-key-b"));
    conn.close().expect("close raw sqlite");

    // Same public key at another tunnel address stays the same device row.
    let moved = signer
        .issue_verified(
            HandoffPeer::wireguard_peer("public-key-a", "10.7.0.99".parse().unwrap(), None),
            now + 1,
        )
        .expect("moved WG handoff");
    let moved_record = match registry
        .observe_verified(&moved, now + 1)
        .expect("observe moved")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected moved active device, got {other:?}"),
    };
    assert_eq!(moved_record.device_id, confirmed.device_id);
    assert_eq!(moved_record.session_count, 2);
    json_parity::<_, core::DeviceRecord>(&moved_record, "DeviceRecord moved");

    // A different public key at the same tunnel address is a different device.
    let second = signer
        .issue_verified(
            HandoffPeer::wireguard_peer(
                "public-key-b",
                "10.7.0.2".parse().unwrap(),
                Some("Phone A".into()),
            ),
            now + 1,
        )
        .expect("second WG handoff");
    let second_record = match registry
        .observe_verified(&second, now + 1)
        .expect("observe second")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected second active device, got {other:?}"),
    };
    assert_ne!(second_record.device_id, confirmed.device_id);
    assert_ne!(second_record.display_name, confirmed.display_name);
    assert_eq!(second_record.transport, DeviceTransport::WireGuard);
    assert_eq!(second_record.confidence, "confirmed");

    // inferred: TUN source IP, scoped by network/instance/generation.
    let tun_ip: std::net::IpAddr = "192.168.3.190".parse().unwrap();
    let inferred_verified = signer
        .issue_verified(
            HandoffPeer::tun_source_ip(tun_ip, Some("Tablet".into())),
            now,
        )
        .expect("verified TUN handoff");
    let inferred = match registry
        .observe_verified(&inferred_verified, now)
        .expect("observe TUN")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected inferred active device, got {other:?}"),
    };
    assert_eq!(inferred.transport, DeviceTransport::SingBox);
    assert_eq!(inferred.identity_source, "tun_source_ip");
    assert_eq!(inferred.confidence, "inferred");
    let core_inferred: core::DeviceRecord = json_parity(&inferred, "DeviceRecord inferred");
    assert_eq!(
        core_inferred.identity_source_typed(),
        Some(core::IdentitySource::TunSourceIp)
    );
    assert_eq!(
        core_inferred.confidence_typed(),
        Some(core::Confidence::Inferred)
    );
    let conn = rusqlite::Connection::open(&db.path).expect("open raw sqlite");
    let identity_key: String = conn
        .query_row(
            "SELECT identity_key FROM devices WHERE device_id = ?1",
            [&inferred.device_id],
            |row| row.get(0),
        )
        .expect("tun identity_key query");
    conn.close().expect("close raw sqlite");
    assert_eq!(
        identity_key,
        core::tun_identity_key("en0/net-a", "gw-1", 10, tun_ip)
    );

    // A reused IP in a new generation is a separate device, not a merged one.
    let next_generation = HandoffSigner::generate_instance_lifetime("gw-1", 11, "en0/net-a")
        .expect("next generation signer");
    let reused = next_generation
        .issue_verified(
            HandoffPeer::tun_source_ip(tun_ip, Some("Tablet".into())),
            now,
        )
        .expect("reused IP handoff");
    let reused_record = match registry
        .observe_verified(&reused, now)
        .expect("observe reused")
    {
        DeviceResolution::Active(record) => record,
        other => panic!("expected new-generation active device, got {other:?}"),
    };
    assert_ne!(reused_record.device_id, inferred.device_id);
    assert_eq!(reused_record.generation, Some(11));
    assert_ne!(
        core::tun_identity_key("en0/net-a", "gw-1", 11, tun_ip),
        core::tun_identity_key("en0/net-a", "gw-1", 10, tun_ip)
    );

    // unknown: never creates a device row and never resolves to one.
    let device_count = registry.list_devices().expect("list devices").len();
    let unknown = signer
        .issue_verified(HandoffPeer::Unknown, now)
        .expect("unknown handoff");
    assert!(matches!(
        registry
            .observe_verified(&unknown, now)
            .expect("observe unknown"),
        DeviceResolution::Unknown
    ));
    assert_eq!(
        registry.list_devices().expect("list devices").len(),
        device_count
    );

    // revoked: remains reserved and resolves as Revoked rather than Active.
    let revoked = registry
        .revoke_device(&confirmed.device_id)
        .expect("revoke device");
    assert_eq!(revoked.status, DeviceStatus::Revoked);
    let core_revoked: core::DeviceRecord = json_parity(&revoked, "DeviceRecord revoked");
    assert_eq!(core_revoked.status, core::DeviceStatus::Revoked);
    assert!(core_revoked.is_revoked());
    assert!(core_revoked.revoked_at_ms.is_some());
    match registry
        .observe_verified(&verified, now + 2)
        .expect("observe revoked")
    {
        DeviceResolution::Revoked(record) => assert_eq!(record.device_id, confirmed.device_id),
        other => panic!("expected Revoked, got {other:?}"),
    }

    // Error wording/validation equivalence through the public rename path.
    for (display_name, expected) in [
        (
            "   ",
            core::normalize_display_name("   ").unwrap_err().to_string(),
        ),
        (
            "bad\nname",
            core::normalize_display_name("bad\nname")
                .unwrap_err()
                .to_string(),
        ),
        (
            &"x".repeat(65),
            core::normalize_display_name(&"x".repeat(65))
                .unwrap_err()
                .to_string(),
        ),
    ] {
        let actual = registry
            .rename_device("missing-device", display_name, None)
            .expect_err("invalid display name must fail before lookup")
            .to_string();
        assert_eq!(
            actual, expected,
            "display name error parity for {display_name:?}"
        );
    }
    assert_eq!(
        core::normalize_display_name("  Phone A  ").unwrap(),
        "Phone A"
    );
    let too_long_notes = "n".repeat(core::MAX_NOTES_CHARS + 1);
    for notes in [too_long_notes.as_str(), "null\0byte"] {
        let expected = core::validate_notes(notes).unwrap_err().to_string();
        let actual = registry
            .rename_device("missing-device", "Valid name", Some(notes))
            .expect_err("invalid notes must fail before lookup")
            .to_string();
        assert_eq!(actual, expected, "notes error parity");
    }
    assert_eq!(
        registry
            .rename_device("missing-device", "Valid", None)
            .unwrap_err()
            .to_string(),
        "device not found: missing-device"
    );
}

#[cfg(target_os = "macos")]
fn sample_wireguard_status(
    health: crate::gateway_transport::GatewayHealth,
) -> crate::wireguard_runtime::WireGuardRuntimeStatus {
    crate::wireguard_runtime::WireGuardRuntimeStatus {
        health,
        listen_addr: Some("0.0.0.0:51820".parse().unwrap()),
        server_public_key: "server key".into(),
        peers: Vec::new(),
        instance_id: "gw-parity".into(),
        started_at_ms: 1_000,
        last_heartbeat_at_ms: 2_000,
        last_error: None,
        events: Vec::new(),
        policy: crate::gateway_transport::TrafficPolicy::new(false),
        traffic_updated_at_ms: 1_500,
        flow_evidence: proxybot_core::FlowEvidenceSnapshot::unavailable(),
        http_captured: 2,
        https_captured: 1,
        dns_queries: 4,
        dns_relayed: 3,
        dns_failures: 1,
        dns_local_addr: Some("127.0.0.1:53".parse().unwrap()),
        rejected_packets: 3,
        ipv6_dropped: 1,
        udp_blocked: 5,
        quic_blocked: 2,
        other_dropped: 0,
        unsupported_protocol_dropped: 1,
        tcp_accepted: 4,
        tcp_completed: 3,
        tcp_active: 1,
        tcp_dropped: 0,
    }
}

#[cfg(target_os = "macos")]
#[test]
fn gateway_transport_policies_counters_and_snapshot_match_lite() {
    use crate::gateway_transport::{
        Capability, GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot,
        GatewaySnapshot, GatewayStatus, PeerContext, PreflightReport,
        TrafficObservability as LiteTraffic, TrafficPolicy, TransportCapabilities, TransportId,
    };

    // MIN-29: the legacy default stays SingBox; maturity labels are shared
    // between Lite/engine and core.
    assert_eq!(
        crate::gateway_transport::LEGACY_DEFAULT_TRANSPORT,
        TransportId::SingBox
    );
    // WireGuard constructor parity for every health class (counter freshness).
    for health in [
        GatewayHealth::Running,
        GatewayHealth::Stopped,
        GatewayHealth::Exited,
        GatewayHealth::Stale,
        GatewayHealth::Starting,
        GatewayHealth::Stopping,
        GatewayHealth::RecoveryFailed,
        GatewayHealth::Unsupported,
        GatewayHealth::Unknown,
    ] {
        let status = sample_wireguard_status(health);
        let lite = status.traffic_observability();
        let lite_core: core::TrafficObservability =
            json_parity(&lite, "TrafficObservability::wireguard");
        let core_counters: core::TrafficCounters = json_parity(&lite.counters, "TrafficCounters");
        let core_health: core::GatewayHealth = json_parity(&health, "GatewayHealth");
        let core_built = core::TrafficObservability::wireguard(
            core_counters,
            core_health,
            status.traffic_updated_at_ms,
        );
        assert_eq!(
            core_built, lite_core,
            "wireguard constructor parity for {health:?}"
        );
        assert_eq!(core_built.counters_summary(), lite.counters_summary());
        assert_eq!(core_built.policy_summary(), lite.policy_summary());
    }
    // The default health is the one with no explicit state.
    let default_lite = sample_wireguard_status(GatewayHealth::Unknown).traffic_observability();
    assert_eq!(
        default_lite.counters_status,
        crate::gateway_transport::TrafficCountersStatus::Unavailable
    );

    for block_quic in [false, true] {
        let lite = LiteTraffic::singbox(block_quic);
        let lite_core: core::TrafficObservability =
            json_parity(&lite, "TrafficObservability::singbox");
        let core_built = core::TrafficObservability::singbox(block_quic);
        assert_eq!(core_built, lite_core, "singbox constructor parity");
        assert_eq!(core_built.counters_summary(), lite.counters_summary());
        assert_eq!(core_built.policy_summary(), lite.policy_summary());
    }

    for id in [TransportId::SingBox, TransportId::WireGuard] {
        let lite_caps = TransportCapabilities::for_transport(id);
        let core_caps: core::TransportCapabilities =
            json_parity(&lite_caps, "TransportCapabilities");
        let core_id: core::TransportId = json_parity(&id, "TransportId");
        assert_eq!(
            core_caps,
            core::TransportCapabilities::for_transport(core_id)
        );
        let core_maturity: core::TransportMaturity =
            json_parity(&id.maturity(), "TransportMaturity");
        assert_eq!(core_maturity, core_id.maturity());
        assert_eq!(id.display_label(), core_id.display_label());
        assert_eq!(id.maturity_summary(), core_id.maturity_summary());
        for capability in [
            Capability::RequiresRoot,
            Capability::UsesTun,
            Capability::UsesPf,
            Capability::UsesLaunchd,
            Capability::RequiresExternalBinary,
            Capability::SupportsBlockQuic,
            Capability::SupportsUnprivileged,
            Capability::SupportsTransportConfirmedIdentity,
        ] {
            let core_capability: core::Capability = json_parity(&capability, "Capability");
            assert_eq!(
                lite_caps.contains(capability),
                core_caps.contains(core_capability),
                "capability {capability:?} mismatch for {id:?}"
            );
        }
    }

    let snapshot = GatewaySnapshot {
        transport: TransportId::WireGuard,
        capabilities: TransportCapabilities::for_transport(TransportId::WireGuard),
        health: GatewayHealth::Running,
        policy: TrafficPolicy::new(true),
        traffic: sample_wireguard_status(GatewayHealth::Running).traffic_observability(),
        flow_evidence: core::FlowEvidenceSummary::default(),
        flow_capture_error: None,
        peers: vec![
            PeerContext::wireguard_transport_confirmed(
                "peer-public-key",
                "10.7.0.2".parse().unwrap(),
            )
            .with_display_name("Phone A"),
            PeerContext::inferred_source_ip(TransportId::SingBox, "192.168.3.190".parse().unwrap())
                .with_display_name("Tablet"),
        ],
        lifecycle: Some(GatewayLifecycleSnapshot {
            instance_id: "gw-parity".into(),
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
            errors: vec![],
        },
    };
    let lite_unknown = crate::gateway_transport::TransportTrafficPolicy::unknown();
    let core_unknown: core::TransportTrafficPolicy =
        json_parity(&lite_unknown, "TransportTrafficPolicy::unknown");
    assert_eq!(core_unknown, core::TransportTrafficPolicy::unknown());
    assert_eq!(lite_unknown.summary(), core_unknown.summary());
    let lite_obs_default = LiteTraffic::default();
    let core_obs_default: core::TrafficObservability =
        json_parity(&lite_obs_default, "TrafficObservability::default");
    assert_eq!(core_obs_default, core::TrafficObservability::default());
    let lite_policy_default = TrafficPolicy::default();
    let core_policy_default: core::TrafficPolicy =
        json_parity(&lite_policy_default, "TrafficPolicy::default");
    assert_eq!(core_policy_default, core::TrafficPolicy::default());
    assert!(!core_policy_default.block_quic);

    let core_snapshot: core::GatewaySnapshot = json_parity(&snapshot, "GatewaySnapshot");
    let core_traffic: core::TrafficObservability =
        json_parity(&snapshot.traffic, "TrafficObservability");
    let core_peers: Vec<core::PeerContext> = json_parity(&snapshot.peers, "Vec<PeerContext>");
    assert_eq!(core_snapshot.traffic, core_traffic);
    assert_eq!(core_snapshot.peers, core_peers);
    assert!(core_snapshot.policy.block_quic);

    for transport in [TransportId::SingBox, TransportId::WireGuard] {
        let lite_status = GatewayStatus::stopped(transport);
        let _: core::GatewayStatus = json_parity(&lite_status, "GatewayStatus::stopped");
    }
    let lite_preflight = PreflightReport::not_ready(
        TransportId::WireGuard,
        TransportCapabilities::wireguard_contract(),
        "needs a tunnel",
    );
    let core_preflight: core::PreflightReport = json_parity(&lite_preflight, "PreflightReport");
    assert!(!core_preflight.ready);
    assert_eq!(core_preflight.issues, vec!["needs a tunnel".to_string()]);
    let lite_ready = PreflightReport::ready(TransportId::SingBox, TransportCapabilities::singbox());
    let _: core::PreflightReport = json_parity(&lite_ready, "PreflightReport::ready");

    for handling in [
        crate::gateway_transport::TrafficHandling::Captured,
        crate::gateway_transport::TrafficHandling::Direct,
        crate::gateway_transport::TrafficHandling::Relay,
        crate::gateway_transport::TrafficHandling::Blocked,
        crate::gateway_transport::TrafficHandling::Unsupported,
        crate::gateway_transport::TrafficHandling::Unknown,
    ] {
        let core_handling: core::TrafficHandling = json_parity(&handling, "TrafficHandling");
        assert_eq!(handling.as_str(), core_handling.as_str());
    }
    for inspection in [
        crate::gateway_transport::TrafficInspection::Inspected,
        crate::gateway_transport::TrafficInspection::Uninspected,
        crate::gateway_transport::TrafficInspection::Unknown,
    ] {
        let core_inspection: core::TrafficInspection =
            json_parity(&inspection, "TrafficInspection");
        assert_eq!(inspection.as_str(), core_inspection.as_str());
    }
    for status in [
        crate::gateway_transport::TrafficCountersStatus::Live,
        crate::gateway_transport::TrafficCountersStatus::Stale,
        crate::gateway_transport::TrafficCountersStatus::Unknown,
        crate::gateway_transport::TrafficCountersStatus::Unavailable,
    ] {
        let core_status: core::TrafficCountersStatus =
            json_parity(&status, "TrafficCountersStatus");
        assert_eq!(status.as_str(), core_status.as_str());
    }
}

#[test]
fn sources_and_observability_dtos_and_limits_match_lite() {
    use crate::store::WsFrameInput;

    let db = TempDb::new("observability");
    let store = Store::open(&db.path).expect("open store");
    for row in &[1_i64, 2, 3] {
        store
            .insert(&captured_from_core(&core_summary(
                *row,
                1_000 + row,
                &format!("/p-{row}"),
            )))
            .expect("insert request row");
    }
    let lite_sources = store.sources().expect("solar sources");
    let _: core::SourceGroups = json_parity(&lite_sources, "SourceGroups");

    for i in 0..3_i64 {
        store
            .insert_ws_frame(&WsFrameInput {
                ts_ms: 2_000 + i,
                host: "example.com".into(),
                client_ip: Some("192.168.3.190".into()),
                direction: if i % 2 == 0 { "c2s" } else { "s2c" }.into(),
                opcode: 1,
                size: 5,
                encoding: "utf8".into(),
                payload: "hello".into(),
                truncated: false,
            })
            .expect("insert ws frame");
    }
    let lite_ws_hosts = store.ws_hosts().expect("ws hosts");
    let core_ws_hosts: Vec<core::WsHost> = json_parity(&lite_ws_hosts, "Vec<WsHost>");
    assert_eq!(core_ws_hosts.len(), 1);
    assert_eq!(core_ws_hosts[0].frames, 3);
    let lite_ws_frames = store.ws_frames("example.com", 500).expect("ws frames");
    let core_ws_frames: Vec<core::WsFrameRecord> =
        json_parity(&lite_ws_frames, "Vec<WsFrameRecord>");
    assert_eq!(core_ws_frames.len(), 3);
    assert_eq!(core_ws_frames[0].direction, "c2s");

    // `Store::tls_hosts` caps its answer at 500 most-recent hosts (GROUP BY host).
    assert_eq!(core::TLS_HOSTS_LIMIT, 500);
    for i in 0..(core::TLS_HOSTS_LIMIT as i64 + 1) {
        store
            .insert_tls_attempt(
                1_000 + i,
                &format!("h{i}.test"),
                Some("192.168.3.190"),
                i % 2 == 0,
            )
            .expect("insert tls attempt");
    }
    let lite_tls_hosts = store.tls_hosts().expect("tls hosts");
    assert_eq!(
        lite_tls_hosts.len(),
        core::TLS_HOSTS_LIMIT,
        "Store::tls_hosts must cap at core::TLS_HOSTS_LIMIT"
    );
    let core_tls_hosts: Vec<core::TlsHost> = json_parity(&lite_tls_hosts, "Vec<TlsHost>");
    assert_eq!(core_tls_hosts.len(), core::TLS_HOSTS_LIMIT);
    assert_eq!(core_tls_hosts[0].host, "h500.test");
    assert_eq!(core_tls_hosts[0].last_ts, 1_500);
}

#[test]
fn rules_classification_and_app_rule_json_match_lite() {
    let yaml = r#"
apps:
  - app: WeChat
    domains:
      - weixin.qq.com
      - "*.qq.com"
  - app: Douyin
    domains:
      - douyin.com
  - app: Empty
"#;
    let lite = crate::rules::Rules::parse(yaml).expect("lite parse rules");
    let core_rules: core::RulesDocument = serde_yaml::from_str(yaml).expect("core parse rules");
    for host in [
        "weixin.qq.com",
        "a.qq.com",
        "x.y.qq.com",
        "QQ.COM.",
        "WWW.WEIXIN.QQ.COM",
        "notqq.com",
        "douyin.com",
        "example.com",
        "",
        ".",
    ] {
        assert_eq!(
            lite.classify(host),
            core_rules.classify(host),
            "host {host:?}"
        );
    }
    let lite_rule = crate::rules::AppRule {
        app: "WeChat".into(),
        domains: vec!["weixin.qq.com".into(), "*.qq.com".into()],
    };
    let core_rule: core::AppRule = json_parity(&lite_rule, "AppRule");
    assert_eq!(core_rule.domains.len(), 2);

    // The embedded default rules classify identically for every declared domain
    // and a subdomain sample.
    let lite_default =
        crate::rules::Rules::parse(crate::rules::DEFAULT_RULES_YAML).expect("default rules");
    let core_default: core::RulesDocument =
        serde_yaml::from_str(crate::rules::DEFAULT_RULES_YAML).expect("core default rules");
    assert_eq!(
        lite_default.classify("example.com"),
        core_default.classify("example.com")
    );
    for rule in &core_default.apps {
        for domain in &rule.domains {
            let domain = domain.trim_start_matches("*.");
            for host in [
                domain.to_string(),
                format!("sub.{domain}"),
                format!("{domain}."),
            ] {
                assert_eq!(
                    lite_default.classify(&host),
                    core_default.classify(&host),
                    "default rule host {host}"
                );
            }
        }
    }
}

#[test]
fn sqlite_schema_columns_and_user_version_match_core_baseline() {
    let db = TempDb::new("schema");
    let _store = Store::open(&db.path).expect("open store");
    let conn = rusqlite::Connection::open(&db.path).expect("open raw sqlite");
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version");
    assert_eq!(user_version, core::LITE_SQLITE_USER_VERSION);

    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .expect("sqlite_master query");
    let mut tables: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .expect("query tables")
        .map(Result::unwrap)
        .collect();
    // MIN-39 adds one engine-owned additive schema-negotiation metadata table.
    // It is deliberately outside the four Lite baseline tables in core; MIN-46
    // parity still asserts the exact baseline table/column contract unchanged.
    assert!(
        tables.contains(&proxybot_engine::SCHEMA_METADATA_TABLE.to_string()),
        "missing schema metadata table: {tables:?}"
    );
    tables.retain(|name| name != proxybot_engine::SCHEMA_METADATA_TABLE);
    let core_names: Vec<&str> = core::LITE_SCHEMA_TABLES
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(tables, core_names, "table set/order drift");
    for (name, expected_columns) in core::LITE_SCHEMA_TABLES {
        assert!(core::is_known_lite_table(name));
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({name})"))
            .expect("table_info");
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get(1))
            .expect("query columns")
            .map(Result::unwrap)
            .collect();
        assert_eq!(&columns, *expected_columns, "columns drift for {name}");
    }
    let mut stmt = conn
        .prepare(&format!(
            "SELECT generation, min_reader, max_writer FROM {}",
            proxybot_engine::SCHEMA_METADATA_TABLE
        ))
        .expect("schema metadata query");
    let negotiated: (i64, i64, i64) = stmt
        .query_row([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("schema metadata row");
    assert_eq!(negotiated, (1, 1, 1));
    assert_eq!(
        core::lite_table_columns("requests").unwrap().last(),
        Some(&"error")
    );
}
