//! PB2-D1b engine integration contracts: typed command/query/events, cursor
//! pagination parity, CoreError mapping, identity/revocation semantics, event
//! secret hygiene, legacy database compatibility and lifecycle cancel/shutdown.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use proxybot_core::{
    empty_gateway_status, Command, CommandResult, Confidence, CoreError, CoreErrorKind,
    DeviceResolution, DeviceStatus, DeviceTransport, EventEnvelope, IdentitySource, ListFilter,
    PageCursor, Query, QueryResponse, SetupInfo,
};
use proxybot_engine::device_registry::{ObservedPeer, PeerObservation};
use proxybot_engine::store::{Captured, WsFrameInput};
use proxybot_engine::{Engine, EngineConfig};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-engine-{name}-{}-{}.sqlite",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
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

fn setup() -> SetupInfo {
    SetupInfo {
        platform: "macos".into(),
        data_dir: "/tmp/proxybot-test".into(),
        passthrough_path: "/tmp/proxybot-test/rules/passthrough.txt".into(),
        gateway_supported: true,
        lan_ip: "192.0.2.1".into(),
        quic_policy: "direct".into(),
        proxy_port: 8088,
        transparent_port: 8089,
        web_port: 8899,
        ca_port: 8090,
        ca_url: "http://192.0.2.1:8090/ca.crt".into(),
        ca_page_url: "http://192.0.2.1:8090/".into(),
        gateway_active: false,
    }
}

fn config() -> EngineConfig {
    EngineConfig::new("2.1.1")
        .with_setup(setup())
        .with_gateway_status(Arc::new(|| {
            empty_gateway_status(true, "none", "stopped", None)
        }))
        .with_event_capacity(32)
}

#[allow(clippy::too_many_arguments)]
fn captured(
    ts_ms: i64,
    host: &str,
    path: &str,
    source_type: &str,
    client_ip: Option<&str>,
    identity: &str,
    confidence: &str,
    device_id: Option<&str>,
) -> Captured {
    Captured {
        ts_ms,
        client_ip: client_ip.map(str::to_string),
        source_type: source_type.into(),
        peer_ip: Some("127.0.0.1".into()),
        device_id: device_id.map(str::to_string),
        connection_id: Some("conn-1".into()),
        identity_source: identity.into(),
        confidence: confidence.into(),
        scheme: "https".into(),
        method: "GET".into(),
        host: host.into(),
        path: path.into(),
        status: Some(200),
        duration_ms: Some(5),
        app: None,
        app_source: None,
        req_headers: Vec::new(),
        req_body: None,
        req_truncated: false,
        req_body_state: "none".into(),
        resp_headers: Vec::new(),
        resp_body: None,
        resp_truncated: false,
        content_type: None,
        error: None,
    }
}

fn wg_peer(public_key: &str, tunnel: &str, name: &str) -> PeerObservation {
    PeerObservation {
        transport: DeviceTransport::WireGuard,
        identity_source: IdentitySource::WireGuardPeer,
        confidence: Confidence::Confirmed,
        peer: ObservedPeer::WireGuardPeer {
            transport_peer_id: public_key.into(),
            tunnel_addr: tunnel.parse().unwrap(),
            display_name: Some(name.into()),
        },
        network: "en0/net-a".into(),
        generation: 3,
        instance_id: "gw-1".into(),
    }
}

#[test]
fn typed_queries_commands_and_errors_map_to_core_contract() {
    let db = TempDb::new("typed-api");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();

    let QueryResponse::Setup(info) = engine.query(Query::Setup).unwrap() else {
        panic!("expected setup response");
    };
    assert_eq!(info.platform, "macos");
    assert_eq!(info.proxy_port, 8088);
    let QueryResponse::GatewayStatus(status) = engine.query(Query::GatewayStatus).unwrap() else {
        panic!("expected gateway status response");
    };
    assert_eq!(status.source, "none");
    assert!(!status.available);

    let device = engine
        .observe_verified(&wg_peer("key-a", "10.7.0.2", "Phone"), 1_000)
        .unwrap();
    let DeviceResolution::Active(device) = device else {
        panic!("expected active device");
    };
    assert_eq!(device.transport, DeviceTransport::WireGuard);
    assert_eq!(device.identity_source, "wireguard_peer");
    assert_eq!(device.confidence, "confirmed");

    let summary = engine
        .record_request(&captured(
            1_000,
            "example.test",
            "/api/users",
            "gateway",
            Some("10.7.0.2"),
            "wireguard_peer",
            "confirmed",
            Some(&device.device_id),
        ))
        .unwrap();
    engine
        .record_request(&captured(
            2_000,
            "other.test",
            "/secret",
            "gateway",
            None,
            "unknown",
            "unknown",
            None,
        ))
        .unwrap();

    let QueryResponse::Requests(page) = engine
        .query(Query::ListRequests {
            filter: ListFilter {
                host: Some("example.test".into()),
                ..Default::default()
            },
            limit: 50,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected request page");
    };
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].id, summary.id);
    assert_eq!(
        page.items[0].device_id.as_deref(),
        Some(device.device_id.as_str())
    );

    let QueryResponse::Requests(unknown_page) = engine
        .query(Query::ListRequests {
            filter: ListFilter {
                unknown: Some(true),
                ..Default::default()
            },
            limit: 50,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected request page");
    };
    assert_eq!(unknown_page.total, 1);
    assert_eq!(unknown_page.items[0].host, "other.test");

    let QueryResponse::Request(Some(detail)) = engine
        .query(Query::RequestDetail { id: summary.id })
        .unwrap()
    else {
        panic!("expected request detail");
    };
    assert_eq!(detail.summary.host, "example.test");
    let QueryResponse::Request(None) = engine.query(Query::RequestDetail { id: 999_999 }).unwrap()
    else {
        panic!("missing request should be None");
    };

    let QueryResponse::Sources(sources) = engine.query(Query::Sources).unwrap() else {
        panic!("expected sources");
    };
    assert_eq!(sources.sources.len(), 1);
    assert_eq!(sources.unknown_count, 1);

    let QueryResponse::Devices(devices) = engine.query(Query::ListDevices).unwrap() else {
        panic!("expected devices");
    };
    assert_eq!(devices.len(), 1);
    let QueryResponse::Device(Some(found)) = engine
        .query(Query::Device {
            device_id: device.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected device");
    };
    assert_eq!(found.device_id, device.device_id);
    let QueryResponse::Device(None) = engine
        .query(Query::Device {
            device_id: "missing".into(),
        })
        .unwrap()
    else {
        panic!("missing device should be None");
    };

    let CommandResult::Device(renamed) = engine
        .execute(Command::RenameDevice {
            device_id: device.device_id.clone(),
            display_name: "  My Phone  ".into(),
            notes: Some("owner".into()),
        })
        .unwrap()
    else {
        panic!("expected renamed device");
    };
    assert_eq!(renamed.display_name, "My Phone");
    assert_eq!(renamed.notes, "owner");

    let invalid_name = engine
        .execute(Command::RenameDevice {
            device_id: device.device_id.clone(),
            display_name: " \n ".into(),
            notes: None,
        })
        .unwrap_err();
    assert_eq!(invalid_name.kind(), CoreErrorKind::InvalidInput);
    assert!(matches!(invalid_name, CoreError::InvalidDisplayName { .. }));
    assert_eq!(
        invalid_name.to_string(),
        "display name must be 1..=64 non-control characters"
    );

    let missing = engine
        .execute(Command::RevokeDevice {
            device_id: "dev_missing".into(),
        })
        .unwrap_err();
    assert_eq!(missing.kind(), CoreErrorKind::NotFound);
    assert_eq!(missing.to_string(), "device not found: dev_missing");

    let CommandResult::Device(revoked) = engine
        .execute(Command::RevokeDevice {
            device_id: device.device_id.clone(),
        })
        .unwrap()
    else {
        panic!("expected revoked device");
    };
    assert_eq!(revoked.status, DeviceStatus::Revoked);
    let DeviceResolution::Revoked(_) = engine
        .observe_verified(&wg_peer("key-a", "10.7.0.2", "Phone"), 2_000)
        .unwrap()
    else {
        panic!("revoked key must stay revoked");
    };

    // Delete conflict on a second active device maps to Conflict.
    let second = engine
        .observe_verified(&wg_peer("key-b", "10.7.0.3", "My Phone"), 3_000)
        .unwrap();
    let DeviceResolution::Active(second) = second else {
        panic!("expected second active device");
    };
    assert_ne!(second.display_name, "My Phone");
    let conflict = engine
        .execute(Command::RenameDevice {
            device_id: second.device_id.clone(),
            display_name: "My Phone".into(),
            notes: None,
        })
        .unwrap_err();
    assert_eq!(conflict.kind(), CoreErrorKind::Conflict);
    assert_eq!(
        conflict.to_string(),
        "display name already in use: My Phone"
    );

    let deleted = engine
        .execute(Command::DeleteDevice {
            device_id: device.device_id.clone(),
        })
        .unwrap();
    assert!(matches!(
        deleted,
        CommandResult::DeviceDeleted(ref response)
            if response.deleted && response.device_id == device.device_id
    ));
    let missing_delete = engine
        .execute(Command::DeleteDevice {
            device_id: device.device_id,
        })
        .unwrap_err();
    assert_eq!(missing_delete.kind(), CoreErrorKind::NotFound);

    let cleared = engine.execute(Command::ClearCaptures).unwrap();
    assert_eq!(cleared, CommandResult::CapturesCleared);
    let QueryResponse::Requests(empty) = engine
        .query(Query::ListRequests {
            filter: ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected empty page");
    };
    assert_eq!(empty.total, 0);
    assert!(empty.items.is_empty());

    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn cursor_and_filter_sql_twin_matches_core_predicate() {
    let db = TempDb::new("cursor-filter");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    let mut rows = Vec::new();
    for index in 0..12_i64 {
        let host = if index % 2 == 0 {
            "example.test"
        } else {
            "sub.example.test"
        };
        let mut row = captured(
            1_000 + index / 2,
            host,
            &format!("/item-{index}"),
            "gateway",
            Some("192.0.2.10"),
            "tun_source_ip",
            "inferred",
            None,
        );
        row.method = if index % 3 == 0 {
            "POST".into()
        } else {
            "GET".into()
        };
        row.app = if index % 4 == 0 {
            Some("WeChat".into())
        } else {
            None
        };
        rows.push(engine.record_request(&row).unwrap());
    }
    let filter = ListFilter {
        q: Some("item-".into()),
        ..Default::default()
    };
    let mut all = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    loop {
        let QueryResponse::Requests(page) = engine
            .query(Query::ListRequests {
                filter: filter.clone(),
                limit: 5,
                cursor,
            })
            .unwrap()
        else {
            panic!("expected requests");
        };
        assert_eq!(page.total, 12);
        all.extend(page.items.iter().map(|row| row.id));
        match page.next_cursor.as_deref().map(PageCursor::parse) {
            Some(Some(next)) => cursor = Some(next),
            Some(None) => panic!("invalid cursor from engine"),
            None => break,
        }
    }
    let mut expected: Vec<i64> = rows.iter().map(|row| row.id).collect();
    expected.sort_by_key(|id| {
        let row = rows.iter().find(|row| row.id == *id).unwrap();
        std::cmp::Reverse((row.ts, row.id))
    });
    assert_eq!(all, expected);

    // The SQL twin and core predicate agree for every filter case.
    let filters = [
        filter,
        ListFilter {
            host: Some("example.test".into()),
            ..Default::default()
        },
        ListFilter {
            method: Some("post".into()),
            ..Default::default()
        },
        ListFilter {
            app: Some("WeChat".into()),
            ..Default::default()
        },
        ListFilter {
            status: Some("2".into()),
            ..Default::default()
        },
        ListFilter {
            unknown: Some(true),
            ..Default::default()
        },
    ];
    for filter in filters {
        let QueryResponse::Requests(page) = engine
            .query(Query::ListRequests {
                filter: filter.clone(),
                limit: 1000,
                cursor: None,
            })
            .unwrap()
        else {
            panic!("expected requests");
        };
        let mut expected: Vec<i64> = rows
            .iter()
            .filter(|row| filter.matches(row))
            .map(|row| row.id)
            .collect();
        expected.sort_unstable();
        let mut actual: Vec<i64> = page.items.iter().map(|row| row.id).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "filter mismatch for {filter:?}");
    }
    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn events_are_typed_filtered_and_never_carry_headers_or_bodies() {
    let db = TempDb::new("events");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    let mut receiver = engine.subscribe();
    let mut row = captured(
        1_000,
        "example.test",
        "/api/users",
        "local_proxy",
        Some("127.0.0.1"),
        "unknown",
        "unknown",
        None,
    );
    row.req_headers = vec![("authorization".into(), "Bearer super-secret-token".into())];
    row.req_body = Some(b"secret-request-body".to_vec());
    row.req_body_state = "complete".into();
    row.resp_headers = vec![("set-cookie".into(), "session=super-secret-cookie".into())];
    row.resp_body = Some(b"secret-response-body".to_vec());
    let summary = engine.record_request(&row).unwrap();
    let event = receiver.try_recv().expect("request event");
    assert!(matches!(
        &event,
        EventEnvelope::Request { request } if request.id == summary.id && request.host == "example.test"
    ));
    let raw = serde_json::to_string(&event).unwrap();
    assert!(raw.starts_with("{\"type\":\"request\",\"request\":{"));
    for secret in [
        "super-secret-token",
        "secret-request-body",
        "super-secret-cookie",
        "secret-response-body",
        "authorization",
        "set-cookie",
    ] {
        assert!(!raw.contains(secret), "event leaked {secret}");
    }
    let filter = ListFilter {
        host: Some("example.test".into()),
        ..Default::default()
    };
    assert!(event.passes_filter(&filter));
    assert!(!event.passes_filter(&ListFilter {
        host: Some("other.test".into()),
        ..Default::default()
    }));

    let frame = WsFrameInput {
        ts_ms: 2_000,
        host: "socket.example.test".into(),
        client_ip: Some("127.0.0.1".into()),
        direction: "c2s".into(),
        opcode: 1,
        size: 20,
        encoding: "text".into(),
        payload: "secret-ws-payload".into(),
        truncated: false,
    };
    engine.record_ws_frame(&frame).unwrap();
    let ws_event = receiver.try_recv().expect("ws event");
    let raw = serde_json::to_string(&ws_event).unwrap();
    assert_eq!(raw, "{\"type\":\"ws\",\"host\":\"socket.example.test\"}");
    assert!(!raw.contains("secret-ws-payload"));
    assert!(ws_event.passes_filter(&filter));
    assert!(!raw.contains("secret"));

    let QueryResponse::WsHosts(hosts) = engine.query(Query::WsHosts).unwrap() else {
        panic!("expected ws hosts");
    };
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].host, "socket.example.test");
    let QueryResponse::WsFrames(frames) = engine
        .query(Query::WsFrames {
            host: "socket.example.test".into(),
            limit: 500,
        })
        .unwrap()
    else {
        panic!("expected ws frames");
    };
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].payload, "secret-ws-payload");
    let QueryResponse::WsFrames(empty_frames) = engine
        .query(Query::WsFrames {
            host: String::new(),
            limit: 500,
        })
        .unwrap()
    else {
        panic!("expected empty ws frames");
    };
    assert!(empty_frames.is_empty());

    engine
        .record_tls_attempt(3_000, "pinned.example.test", Some("127.0.0.1"), true)
        .unwrap();
    let QueryResponse::TlsHosts(tls) = engine.query(Query::TlsHosts).unwrap() else {
        panic!("expected tls hosts");
    };
    assert_eq!(tls.len(), 1);
    assert!(tls[0].passthrough);

    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn lifecycle_cancel_shutdown_and_join_reject_follow_up_work() {
    let db = TempDb::new("lifecycle-cancel");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    assert!(engine.query(Query::Sources).is_ok());
    engine.cancel().unwrap();
    let error = engine.query(Query::Sources).unwrap_err();
    assert_eq!(error, CoreError::Cancelled);
    assert_eq!(error.kind(), CoreErrorKind::Unavailable);
    engine.join().unwrap();
    assert_eq!(
        engine.query(Query::Sources).unwrap_err(),
        CoreError::Cancelled
    );
    drop(engine);

    let db = TempDb::new("lifecycle-shutdown");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    engine.shutdown().unwrap();
    let error = engine.execute(Command::ClearCaptures).unwrap_err();
    assert_eq!(error, CoreError::Closed);
    assert_eq!(error.to_string(), "engine closed");
    engine.join().unwrap();
    assert_eq!(
        engine
            .record_request(&captured(
                1,
                "late.test",
                "/",
                "local_proxy",
                None,
                "unknown",
                "unknown",
                None
            ))
            .unwrap_err(),
        CoreError::Closed
    );
    drop(engine);

    // join() alone stops an active engine cleanly.
    let db = TempDb::new("lifecycle-join");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    engine.join().unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
}

#[test]
fn sqlite_schema_matches_core_baseline_and_legacy_database_is_forward_compatible() {
    let db = TempDb::new("schema");
    let engine = Engine::open_with_config(&db.path, config()).unwrap();
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);

    let conn = rusqlite::Connection::open(&db.path).unwrap();
    let user_version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, proxybot_core::LITE_SQLITE_USER_VERSION);
    for (table, expected_columns) in proxybot_core::LITE_SCHEMA_TABLES {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(|row| row.unwrap())
            .collect();
        assert_eq!(&columns, expected_columns, "schema drift in {table}");
    }
    drop(conn);

    // A pre-D1b Lite database (no devices table, no req_body_state column)
    // opens, migrates additively and keeps its rows queryable.
    let legacy = TempDb::new("legacy-engine");
    let conn = rusqlite::Connection::open(&legacy.path).unwrap();
    conn.execute_batch(
        r#"
        CREATE TABLE requests (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            client_ip TEXT,
            source_type TEXT NOT NULL DEFAULT 'local_proxy',
            peer_ip TEXT,
            connection_id TEXT,
            identity_source TEXT NOT NULL DEFAULT 'unknown',
            confidence TEXT NOT NULL DEFAULT 'unknown',
            scheme TEXT NOT NULL,
            method TEXT NOT NULL,
            host TEXT NOT NULL,
            path TEXT NOT NULL,
            status INTEGER,
            duration_ms INTEGER,
            app TEXT,
            app_source TEXT,
            req_headers TEXT NOT NULL,
            req_body BLOB,
            req_truncated INTEGER NOT NULL DEFAULT 0,
            resp_headers TEXT NOT NULL,
            resp_body BLOB,
            resp_truncated INTEGER NOT NULL DEFAULT 0,
            content_type TEXT,
            error TEXT
        );
        INSERT INTO requests (ts, source_type, client_ip, identity_source, confidence,
            scheme, method, host, path, req_headers, resp_headers)
        VALUES (100, 'gateway', '192.168.3.10', 'tun_source_ip', 'inferred',
            'http', 'GET', 'legacy.test', '/old', '[]', '[]');
        "#,
    )
    .unwrap();
    drop(conn);
    let engine = Engine::open_with_config(&legacy.path, config()).unwrap();
    let QueryResponse::Requests(page) = engine
        .query(Query::ListRequests {
            filter: ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected legacy page");
    };
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].identity_source, "tun_source_ip");
    let QueryResponse::Devices(devices) = engine.query(Query::ListDevices).unwrap() else {
        panic!("expected devices");
    };
    assert!(devices.is_empty());
    engine.shutdown().unwrap();
    engine.join().unwrap();
}
