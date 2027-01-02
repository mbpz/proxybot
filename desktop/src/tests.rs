//! Headless regression, typed bridge, real-engine integration and redaction tests
//! for the D3 shell. Production `AppState::new` uses the real `EngineBackend`;
//! `cfg(test)` mock/custom backends exist only for deterministic injection tests.

use crate::app::{
    AppConfig, AppState, ConnectionTestTarget, OperationState, Phase, SnapshotState, ToastKind,
    TrafficFilterDraft,
};
use crate::bridge::{
    AppSnapshot, BackendErrorKind, BridgeBackend, BridgeBackendError, BridgeCommand, BridgeConfig,
    BridgeEvent, BridgeSubmitError, ConnectionState, EngineBridge, MockEngineBackend,
    OperationKind, TrafficLiveBatch, TrafficQueryData, TrafficQueryResponse,
};
use crate::lifecycle;
use crate::navigation::NavRoute;
use crate::product::TestState;
use crate::rune_ui::RuneUi;
use crate::traffic::{
    DETAIL_CACHE_MAX_BYTES, DETAIL_CACHE_MAX_ENTRIES, MAX_TRAFFIC_LIVE_BATCH_ROWS, TrafficFilter,
    TrafficQueryKind, TrafficRow, TrafficUiState,
};
use proxybot_core::{DeviceRecord, DeviceStatus, DeviceTransport, RequestSummary, TransportId};
use proxybot_engine::store::{Captured, WsFrameInput};
use proxybot_engine::{Engine, ProfileError, ProfileLease};
use rune::{ClipboardContent, Env, Ime, Key, KeyEvent, QuitReason, Runtime, TextEdit};
use rusqlite::{Connection, params};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

static PROFILE_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempProfile {
    dir: PathBuf,
}

impl TempProfile {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-desktop-{label}-{}-{}",
            std::process::id(),
            PROFILE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp profile dir");
        Self { dir }
    }

    fn config(&self, traffic_rows: usize) -> AppConfig {
        let proxy_port = reserve_port();
        let transparent_port = reserve_port();
        AppConfig {
            bridge: BridgeConfig::default()
                .with_heartbeat_ms(0)
                .with_refresh_delay_ms(250)
                .with_reconnect_delay_ms(250)
                .with_worker_event_refresh_ms(10)
                .with_traffic_rows(traffic_rows),
            data_dir: self.dir.clone(),
            proxy_port,
            transparent_port,
            web_port: 0,
            ca_port: 0,
            bind_lan: false,
            auto_exit_ms: None,
            status_file: None,
            initial_route: NavRoute::Traffic,
            traffic_page_limit: 200,
        }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("history.sqlite")
    }
}

impl Drop for TempProfile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn reserve_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("reserve port");
    listener.local_addr().expect("local addr").port()
}

fn mock_config() -> AppConfig {
    AppConfig {
        bridge: BridgeConfig::default()
            .with_heartbeat_ms(0)
            .with_refresh_delay_ms(250)
            .with_reconnect_delay_ms(250)
            .with_traffic_rows(64),
        data_dir: std::env::temp_dir().join(format!(
            "proxybot-desktop-unused-mock-{}",
            std::process::id()
        )),
        proxy_port: 0,
        transparent_port: 0,
        web_port: 0,
        ca_port: 0,
        bind_lan: false,
        auto_exit_ms: None,
        status_file: None,
        initial_route: NavRoute::Traffic,
        traffic_page_limit: 200,
    }
}

fn real_headless(profile: &TempProfile, rows: usize) -> Runtime<AppState> {
    RuneUi::headless_with_state(AppState::new(profile.config(rows)))
}

fn wait_for_snapshot(rt: &mut Runtime<AppState>, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        rt.frame(1.0 / 60.0);
        if matches!(rt.state.snapshot, SnapshotState::Ready(_)) && rt.state.traffic.loaded_once {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "snapshot not ready; connection={:?} error={:?}",
            rt.state.connection,
            rt.state.last_error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_error(rt: &mut Runtime<AppState>, timeout: Duration) -> (BackendErrorKind, String) {
    let deadline = Instant::now() + timeout;
    loop {
        rt.frame(1.0 / 60.0);
        if let SnapshotState::Error(message) = &rt.state.snapshot
            && let Some(kind) = rt.state.error_kind
        {
            return (kind, message.as_str().to_string());
        }
        assert!(
            Instant::now() < deadline,
            "error snapshot not reached; connection={:?} last={}",
            rt.state.connection,
            rt.state.last_event
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until(
    rt: &mut Runtime<AppState>,
    timeout: Duration,
    mut condition: impl FnMut(&AppState) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        rt.frame(1.0 / 60.0);
        if condition(&rt.state) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "condition not reached; operation={} connection={} last={} error={:?}",
            rt.state.operation.label(),
            rt.state.connection.label(),
            rt.state.last_event,
            rt.state.last_error
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn temp_status_path(label: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "proxybot-desktop-{label}-{}-{}.json",
        std::process::id(),
        PROFILE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

fn seed_request(db: &Path, host: &str, path: &str) -> i64 {
    let engine = Engine::open(db).expect("open seed engine");
    let summary = engine
        .record_request(&Captured {
            ts_ms: 1_000,
            client_ip: Some("127.0.0.1".into()),
            source_type: "local_proxy".into(),
            peer_ip: None,
            device_id: None,
            connection_id: None,
            identity_source: "unknown".into(),
            confidence: "unknown".into(),
            scheme: "http".into(),
            method: "GET".into(),
            host: host.into(),
            path: path.into(),
            status: Some(200),
            duration_ms: Some(12),
            app: None,
            app_source: None,
            req_headers: vec![("authorization".into(), "Bearer SEED-TOKEN-SECRET".into())],
            req_body: Some(b"SEED-BODY-SECRET".to_vec()),
            req_truncated: false,
            req_body_state: "complete".into(),
            resp_headers: vec![],
            resp_body: None,
            resp_truncated: false,
            content_type: None,
            error: None,
        })
        .expect("record seed request");
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);
    summary.id
}

fn seed_many_requests(db: &Path, rows: usize) {
    // Open the real engine once to create/migrate the exact schema.
    let engine = Engine::open(db).expect("open seed engine for schema");
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);
    let mut conn = Connection::open(db).expect("open fixture sqlite");
    let tx = conn.transaction().expect("fixture tx");
    {
        let mut stmt = tx
            .prepare(
                "INSERT INTO requests (ts, source_type, identity_source, confidence, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated) VALUES (?1, 'local_proxy', 'unknown', 'unknown', 'http', ?2, ?3, ?4, ?5, ?6, '[]', NULL, 0, '[]', NULL, 0)",
            )
            .expect("prepare fixture insert");
        for i in 0..rows {
            stmt.execute(params![
                1_000 + i as i64,
                if i % 3 == 0 { "GET" } else { "POST" },
                if i % 2 == 0 {
                    "api.fixture.invalid"
                } else {
                    "cdn.fixture.invalid"
                },
                format!("/item/{i}"),
                if i % 11 == 0 { 404 } else { 200 },
                (i % 97) as i64 + 3,
            ])
            .expect("insert fixture request");
        }
    }
    tx.commit().expect("commit fixture rows");
}

fn seed_d4_traffic_fixture(profile: &TempProfile) -> (Vec<RequestSummary>, u64) {
    let db = profile.db_path();
    let engine = Engine::open(&db).expect("open D4 fixture engine");
    type FixtureSpec = (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        Option<u16>,
        Option<&'static str>,
        Option<&'static str>,
    );
    let specs: &[FixtureSpec] = &[
        (
            "GET",
            "api.example.test",
            "/v1/items",
            "local_proxy",
            Some(200),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "POST",
            "api.example.test",
            "/v1/items",
            "local_proxy",
            Some(201),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "GET",
            "cdn.example.test",
            "/static/app.js",
            "local_proxy",
            Some(200),
            Some("Douyin"),
            Some("192.168.1.11"),
        ),
        (
            "PUT",
            "api.example.test",
            "/v2/user",
            "gateway",
            Some(204),
            Some("Alipay"),
            Some("10.7.0.2"),
        ),
        (
            "DELETE",
            "other.example.test",
            "/v1/delete",
            "gateway",
            Some(404),
            None,
            Some("10.7.0.3"),
        ),
        (
            "GET",
            "api.example.test",
            "/v1/error",
            "local_proxy",
            Some(500),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "GET",
            "cdn.example.test",
            "/v1/items/1",
            "local_proxy",
            Some(301),
            Some("Douyin"),
            Some("192.168.1.11"),
        ),
        (
            "POST",
            "other.example.test",
            "/v1/items",
            "gateway",
            Some(400),
            Some("Taobao"),
            Some("10.7.0.4"),
        ),
        (
            "HEAD",
            "api.example.test",
            "/v1/items",
            "local_proxy",
            None,
            None,
            None,
        ),
        (
            "PATCH",
            "api.example.test",
            "/v1/items/9",
            "local_proxy",
            Some(200),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "GET",
            "cdn.example.test",
            "/v1/items/2",
            "gateway",
            Some(404),
            Some("Douyin"),
            Some("10.7.0.5"),
        ),
        (
            "OPTIONS",
            "api.example.test",
            "/v1/options",
            "local_proxy",
            Some(200),
            None,
            Some("192.168.1.10"),
        ),
        (
            "GET",
            "api.example.test",
            "/v1/items?token=D4-PATH-SECRET",
            "local_proxy",
            Some(200),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "POST",
            "other.example.test",
            "/v1/items2",
            "local_proxy",
            Some(502),
            Some("WeChat"),
            Some("192.168.1.10"),
        ),
        (
            "GET",
            "cdn.example.test",
            "/v1/items3",
            "local_proxy",
            Some(200),
            Some("Bilibili"),
            Some("192.168.1.12"),
        ),
        (
            "GET",
            "api.example.test",
            "/v1/items4",
            "gateway",
            Some(200),
            Some("WeChat"),
            Some("10.7.0.6"),
        ),
    ];
    let mut summaries = Vec::new();
    for (index, spec) in specs.iter().enumerate() {
        let (method, host, path, source, status, app, client_ip) = *spec;
        let captured = Captured {
            ts_ms: 5_000 + index as i64 * 100,
            client_ip: client_ip.map(str::to_string),
            source_type: source.into(),
            peer_ip: None,
            device_id: if source == "gateway" {
                Some("dev-d4".into())
            } else {
                None
            },
            connection_id: Some(format!("conn-{}", index + 1)),
            identity_source: if source == "gateway" {
                "wireguard".into()
            } else {
                "unknown".into()
            },
            confidence: if source == "gateway" {
                "confirmed".into()
            } else {
                "unknown".into()
            },
            scheme: if index % 4 == 0 {
                "https".into()
            } else {
                "http".into()
            },
            method: method.into(),
            host: host.into(),
            path: path.into(),
            status,
            duration_ms: Some(10 + index as u64 * 7),
            app: app.map(str::to_string),
            app_source: app.map(|_| "rule".to_string()),
            req_headers: vec![
                ("host".into(), host.into()),
                ("authorization".into(), "Bearer D4-HEADER-SECRET".into()),
                ("x-content-type".into(), "application/json".into()),
            ],
            req_body: Some(br#"{"secret":"D4-BODY-SECRET","quote":"'$(x)'"}"#.to_vec()),
            req_truncated: false,
            req_body_state: "complete".into(),
            resp_headers: vec![("content-type".into(), "application/json".into())],
            resp_body: Some(b"D4-RESP-SECRET".to_vec()),
            resp_truncated: false,
            content_type: Some("application/json".into()),
            error: if index == 5 {
                Some("upstream failed token=D4-ERROR-SECRET".into())
            } else {
                None
            },
        };
        summaries.push(
            engine
                .record_request(&captured)
                .expect("record D4 fixture request"),
        );
    }
    // Newest special row with large response body + WS + TLS + error.
    let special = engine
        .record_request(&Captured {
            ts_ms: 50_000,
            client_ip: Some("10.7.0.2".into()),
            source_type: "gateway".into(),
            peer_ip: Some("10.7.0.2".into()),
            device_id: Some("dev-special".into()),
            connection_id: Some("conn-special".into()),
            identity_source: "wireguard".into(),
            confidence: "confirmed".into(),
            scheme: "https".into(),
            method: "POST".into(),
            host: "api.example.test".into(),
            path: "/ws?token=D4-PATH-SECRET".into(),
            status: Some(500),
            duration_ms: Some(321),
            app: Some("WeChat".into()),
            app_source: Some("rule".into()),
            req_headers: {
                let mut headers = vec![
                    ("host".into(), "api.example.test".into()),
                    ("authorization".into(), "Bearer D4-HEADER-SECRET".into()),
                    ("x-inject".into(), "a'b\"$(echo PWNED)".into()),
                ];
                for index in 0..140 {
                    headers.push((format!("x-extra-{index}"), format!("value-{index}")));
                }
                headers.push((
                    "x-full-header".into(),
                    format!("{}D4-HEADER-TAIL", "H".repeat(5_000)),
                ));
                headers
            },
            req_body: Some(br#"{"secret":"D4-BODY-SECRET","quote":"'$(x)'"}"#.to_vec()),
            req_truncated: false,
            req_body_state: "complete".into(),
            resp_headers: vec![("content-type".into(), "application/octet-stream".into())],
            resp_body: Some({
                let mut body = b"D4-RESP-SECRET".to_vec();
                body.extend(std::iter::repeat_n(b'A', 30_000));
                body
            }),
            resp_truncated: false,
            content_type: Some("application/octet-stream".into()),
            error: Some("upstream timeout token=D4-ERROR-SECRET".into()),
        })
        .expect("record D4 special fixture request");
    engine
        .record_ws_frame(&WsFrameInput {
            ts_ms: 50_001,
            host: "api.example.test".into(),
            client_ip: Some("10.7.0.2".into()),
            direction: "c2s".into(),
            opcode: 1,
            size: 28,
            encoding: "utf8".into(),
            payload: "{\"ws\":\"D4-WS-SECRET\"}".into(),
            truncated: false,
        })
        .expect("record D4 ws frame");
    engine
        .record_tls_attempt(50_002, "api.example.test", Some("10.7.0.2"), false)
        .expect("record D4 tls attempt");
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);
    summaries.push(special.clone());
    (summaries, special.id as u64)
}

fn wait_traffic_idle(rt: &mut Runtime<AppState>, timeout: Duration) {
    wait_until(rt, timeout, |state| {
        state.traffic.loaded_once
            && !state.traffic.loading
            && !state.traffic.loading_older
            && state.traffic.active_request.is_none()
            && state.traffic.older_request.is_none()
    });
}

fn expected_traffic_ids(fixtures: &[RequestSummary], filter: &TrafficFilter) -> Vec<u64> {
    let core = filter.core_list_filter();
    let path = filter.path.trim().to_ascii_lowercase();
    let q = filter.q.trim().to_ascii_lowercase();
    let mut rows: Vec<&RequestSummary> = fixtures
        .iter()
        .filter(|summary| {
            if !core.matches(summary) {
                return false;
            }
            if !path.is_empty() && !summary.path.to_ascii_lowercase().contains(&path) {
                return false;
            }
            if !path.is_empty() && !q.is_empty() {
                let hit = [
                    summary.host.as_str(),
                    summary.path.as_str(),
                    summary.app.as_deref().unwrap_or(""),
                ]
                .iter()
                .any(|value| value.to_ascii_lowercase().contains(&q));
                if !hit {
                    return false;
                }
            }
            true
        })
        .collect();
    rows.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| b.id.cmp(&a.id)));
    rows.into_iter().map(|summary| summary.id as u64).collect()
}

fn set_filter_draft(rt: &mut Runtime<AppState>, filter: &TrafficFilter) {
    rt.state.traffic_filter_draft = TrafficFilterDraft {
        q: TextEdit::new(&filter.q),
        host: TextEdit::new(&filter.host),
        path: TextEdit::new(&filter.path),
        app: TextEdit::new(&filter.app),
        method: TextEdit::new(&filter.method),
        status: TextEdit::new(&filter.status),
        source: TextEdit::new(&filter.source),
    };
}

fn collect_all_ui_pages(rt: &mut Runtime<AppState>) -> Vec<u64> {
    wait_traffic_idle(rt, Duration::from_secs(10));
    loop {
        if rt.state.traffic.next_cursor.is_none() {
            break;
        }
        rt.click("traffic-load-older-button");
        rt.frame(1.0 / 60.0);
        wait_traffic_idle(rt, Duration::from_secs(10));
    }
    rt.state.traffic.rows.iter().map(|row| row.id).collect()
}

fn assert_profile_released_and_listeners_closed(profile: &TempProfile, proxy_port: u16) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if TcpStream::connect(("127.0.0.1", proxy_port)).is_err() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "capture proxy listener still accepting after cleanup"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let lease = ProfileLease::acquire(&profile.dir).expect("profile lease released after cleanup");
    assert!(lease.is_active());
}

#[test]
fn headless_shell_renders_navigation_theme_and_chinese_draft() {
    let profile = TempProfile::new("shell");
    let mut rt = real_headless(&profile, 64);
    rt.frame(0.0);
    for key in [
        "app-root",
        "app-header",
        "app-brand-logo",
        "theme-toggle",
        "copy-diagnostics-button",
        "nav-home",
        "nav-devices",
        "nav-activity",
        "nav-rules",
        "nav-settings",
        "nav-advanced",
        "bridge-status",
        "refresh-button",
        "cancel-button",
        "disconnect-button",
        "reconnect-button",
    ] {
        assert!(rt.find(key).is_some(), "missing keyed element {key}");
    }
    rt.click("nav-home");
    rt.frame(0.0);
    assert!(rt.find("page-home").is_some());
    rt.click("nav-activity");
    rt.frame(0.0);
    for key in ["draft-input", "copy-button", "paste-button", "page-traffic"] {
        assert!(rt.find(key).is_some(), "missing traffic widget {key}");
    }
    assert!(rt.state.draft_text().contains("中文"));
    assert!(!rt.state.dark);
    rt.click("theme-toggle");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dark);
    assert!(rt.elements().len() > 15);
}

#[test]
fn headless_navigation_resize_theme_modal_keyboard_and_empty_state() {
    let profile = TempProfile::new("nav");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.set_viewport((1180.0, 820.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.lifecycle.window_size.0 > 0.0);

    for route in [
        NavRoute::Devices,
        NavRoute::Traffic,
        NavRoute::Rules,
        NavRoute::Setup,
        NavRoute::Gateway,
        NavRoute::Home,
    ] {
        rt.click(route.nav_key());
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.route, route);
    }
    assert!(rt.state.navigate_count >= 6);

    // Cmd/Ctrl+number keyboard navigation shortcut: 2 = 设备.
    rt.key(KeyEvent::from(Key::Command('2')));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.route, NavRoute::Devices);
    rt.click("nav-settings");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("page-settings").is_some());
    assert!(rt.find("diagnostics-card").is_none());
    rt.click("nav-advanced");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("diagnostics-card").is_some());
    rt.click("nav-activity");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    // Dangerous confirmation modal: open, Escape cancels, reopen and confirm clears to empty.
    rt.click("danger-clear-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.dialog.is_none());
    rt.click("danger-clear-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Completed {
                kind: OperationKind::ClearTraffic,
                ..
            }
        )
    });
    assert!(rt.state.traffic.rows.is_empty());
    assert!(rt.state.traffic.loaded_once);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("traffic-empty").is_some());
}

#[test]
fn route_change_reveals_cheap_shell_then_full_page_on_follow_up_frame() {
    let profile = TempProfile::new("reveal");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));

    // Light routes were already within budget: they keep their full page in the
    // input's own frame (no shell, no content flash).
    rt.click("nav-devices");
    assert_eq!(rt.state.route, NavRoute::Devices);
    assert!(rt.find("devices-list").is_some());
    assert!(rt.find("page-reveal-shell").is_none());
    rt.click("nav-activity");
    assert_eq!(rt.state.route, NavRoute::Traffic);
    assert!(rt.find("page-traffic").is_some());
    assert!(rt.find("page-reveal-shell").is_none());

    // Heavy destination: the encoded frame for the navigation input is the route
    // shell with user-facing heading/summary (no internal placeholder text, no body).
    rt.click("nav-advanced");
    assert_eq!(rt.state.route, NavRoute::Gateway);
    assert!(rt.find("page-reveal-shell").is_some());
    assert!(rt.find("page-reveal-summary").is_some());
    assert!(rt.find("gateway-page").is_none());
    assert!(rt.find("gateway-wifi-doctor-overall").is_none());
    let gateway_shell = format!("{:?}", rt.elements());
    assert!(gateway_shell.contains("技术信息与高级诊断"));
    for internal in ["D4", "D5", "typed bridge", "留待"] {
        assert!(
            !gateway_shell.contains(internal),
            "first frame leaked internal placeholder text: {internal}"
        );
    }

    // `click` renders the handler's own frame (the reveal shell). The immediate
    // follow-up frame builds the primary Gateway body (status + Wi-Fi card)
    // without any further input; the advanced WireGuard card, doctor checks and
    // detail lists complete on the next automatic frame.
    rt.frame(1.0 / 60.0);
    assert!(rt.find("page-reveal-shell").is_none());
    assert!(rt.find("gateway-page").is_some());
    assert!(rt.find("gateway-wifi-doctor-overall").is_some());
    assert!(rt.find("gateway-wireguard-advanced-card").is_none());
    assert!(rt.find("gateway-wifi-doctor-check-box").is_none());
    rt.frame(1.0 / 60.0);
    assert!(rt.find("gateway-page").is_some());
    assert!(rt.find("gateway-wireguard-advanced-card").is_some());
    assert!(rt.find("gateway-wireguard-doctor-overall").is_some());

    // Setup is the other heavy destination; its shell is also user-facing.
    rt.click("nav-settings");
    assert!(rt.find("page-reveal-shell").is_some());
    assert!(rt.find("page-settings").is_none());
    let setup_shell = format!("{:?}", rt.elements());
    assert!(setup_shell.contains("端口、证书、后台运行与恢复"));
    for internal in ["D4", "D5", "typed bridge", "留待"] {
        assert!(
            !setup_shell.contains(internal),
            "first frame leaked internal placeholder text: {internal}"
        );
    }
    rt.frame(1.0 / 60.0);
    assert!(rt.find("page-reveal-shell").is_none());
    assert!(rt.find("page-settings").is_some());
    assert!(rt.find("diagnostics-card").is_none());

    // Returning to Traffic is immediate and complete (no shell frame).
    rt.click("nav-activity");
    assert!(rt.find("page-reveal-shell").is_none());
    assert!(rt.find("page-traffic").is_some());
}

#[test]
fn gateway_progressive_reveal_completes_doctor_checks_at_regular_and_narrow_widths() {
    use crate::doctor::{GatewayDoctorStatus, test_report};

    let singbox_report = test_report(
        TransportId::SingBox,
        GatewayDoctorStatus::Blocked,
        &[
            ("privileges", GatewayDoctorStatus::Blocked),
            (
                "singbox_version_compatibility",
                GatewayDoctorStatus::Unknown,
            ),
        ],
    );
    let wireguard_report = test_report(
        TransportId::WireGuard,
        GatewayDoctorStatus::Warning,
        &[
            ("privileges", GatewayDoctorStatus::Ok),
            ("wireguard_prerequisites", GatewayDoctorStatus::Warning),
        ],
    );
    for viewport in [(920.0, 720.0), (620.0, 720.0)] {
        let mut state = AppState::with_backend(
            mock_config(),
            MockEngineBackend::new(0)
                .with_gateway_doctor(TransportId::SingBox, Ok(singbox_report.clone()))
                .with_gateway_doctor(TransportId::WireGuard, Ok(wireguard_report.clone())),
        );
        state.route = NavRoute::Traffic;
        state
            .d5_gateway
            .apply_doctor(TransportId::SingBox, &singbox_report);
        state
            .d5_gateway
            .apply_doctor(TransportId::WireGuard, &wireguard_report);
        let mut rt =
            RuneUi::build_app_with_state(state).headless_runtime(viewport, Env::new(false, 1.0));
        rt.frame(1.0 / 60.0);
        rt.click("nav-advanced");
        assert!(rt.find("page-reveal-shell").is_some());
        assert!(rt.find("gateway-wifi-doctor-check-box").is_none());

        // Primary body frame: status + Wi-Fi card stay interactive, but the
        // advanced WireGuard card and doctor check rows are intentionally deferred.
        rt.frame(1.0 / 60.0);
        assert!(rt.find("gateway-page").is_some());
        assert!(rt.find("gateway-wifi-doctor-overall").is_some());
        assert!(rt.find("gateway-wifi-doctor-check-box").is_none());
        assert!(rt.find("gateway-wireguard-advanced-card").is_none());

        // Complete frame automatically adds every card/check without new input.
        rt.frame(1.0 / 60.0);
        for key in [
            "gateway-page",
            "gateway-scroll",
            "gateway-wifi-card",
            "gateway-wifi-doctor-overall",
            "gateway-wifi-doctor-check-box",
            "gateway-wifi-doctor-check-privileges",
            "gateway-wireguard-advanced-card",
            "gateway-wireguard-doctor-overall",
            "gateway-wireguard-doctor-check-box",
            "gateway-wireguard-doctor-check-wireguard_prerequisites",
        ] {
            assert!(
                rt.find(key).is_some(),
                "viewport {viewport:?} full Gateway missing {key}"
            );
        }
        let rendered = format!("{:?}", rt.elements());
        assert!(rendered.contains("doctor overall=BLOCKED"));
        assert!(rendered.contains("doctor overall=WARN"));
        let warnings = rt.overflow_warnings();
        assert!(
            warnings.is_empty(),
            "viewport {viewport:?} progressive Gateway overflow warnings: {warnings:?}"
        );
    }
}

#[test]
fn headless_ime_commit_focus_copy_and_paste_work() {
    let profile = TempProfile::new("ime");
    let mut rt = real_headless(&profile, 64);
    rt.frame(0.0);
    rt.click("draft-input");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.presented_focus_key(), Some("draft-input"));
    rt.ime(Ime::Preedit("zhongwen".into(), Some((8, 8)), Vec::new()));
    rt.frame(1.0 / 60.0);
    rt.ime(Ime::Commit("中文IME提交".into()));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.draft_text().contains("中文IME提交"));

    // Keyboard focus traversal: Tab moves focus away from the textbox.
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_ne!(rt.presented_focus_key(), Some("draft-input"));

    rt.click("copy-button");
    let copy = rt.take_copy_request().expect("copy request");
    assert_eq!(copy.content().text(), rt.state.draft.text);
    assert_eq!(rt.state.draft_copy_count, 1);

    rt.click("paste-button");
    let reqs = rt.take_clipboard_read_requests();
    assert_eq!(reqs.len(), 1);
    assert!(rt.complete_clipboard_read(reqs[0].id, ClipboardContent::new("粘贴中文内容")));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.draft_text().contains("粘贴中文内容"));
    assert_eq!(rt.state.draft_paste_count, 1);
}

#[test]
fn headless_virtual_rows_scroll_and_bounded_window() {
    let profile = TempProfile::new("scroll");
    seed_many_requests(&profile.db_path(), 10_000);
    let mut rt = real_headless(&profile, 10_000);
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.traffic.rows.len(), 200);
    assert_eq!(rt.state.traffic.total, 10_000);
    assert!(rt.state.traffic.next_cursor.is_some());
    assert!(rt.find("row-0").is_some());
    let (_, max_y) = rt.scroll_max_f64("rows-scroll").expect("scroll max");
    assert!(max_y > 5_000.0, "bounded page virtual extent {max_y}");
    let (x, y) = rt.find("rows-scroll").expect("geometry");
    rt.pointer_move(x, y);
    let before = rt.scroll_offset_f64("rows-scroll").unwrap().1;
    for _ in 0..24 {
        rt.wheel(x, y, -300.0);
        rt.frame(1.0 / 60.0);
    }
    let after = rt.scroll_offset_f64("rows-scroll").unwrap().1;
    assert!(
        after > before && after > 1000.0,
        "scroll {before} -> {after}"
    );
    assert!(rt.find("row-0").is_none());
    assert!(rt.find("row-9999").is_none());
}

struct SlowBackend {
    rows: usize,
}

impl BridgeBackend for SlowBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        std::thread::sleep(Duration::from_millis(120));
        MockEngineBackend::new(self.rows).initial_snapshot()
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        MockEngineBackend::new(self.rows).initial_snapshot()
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Ok(AppSnapshot::empty_loading_placeholder())
    }
}

struct InitialErrorBackend;

impl BridgeBackend for InitialErrorBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "startup token=INITIAL-TOKEN-SECRET body=INITIAL-BODY-SECRET",
        ))
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "token=REFRESH-TOKEN-SECRET",
        ))
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "token=CLEAR-TOKEN-SECRET",
        ))
    }
}

struct LongUnbrokenErrorBackend {
    message: String,
}

impl BridgeBackend for LongUnbrokenErrorBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            self.message.clone(),
        ))
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            self.message.clone(),
        ))
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            self.message.clone(),
        ))
    }
}

#[test]
fn long_unbroken_errors_and_toasts_wrap_without_horizontal_overflow() {
    let long_token = format!("D5LONG{}END", "X".repeat(150));
    let long_url = format!("https://example.test/{}?ref=D5LONGEND", "a".repeat(140));
    let long_chinese = "很长的中文错误信息没有空格".repeat(5);
    let message = format!("startup failed at {long_url} and {long_token} {long_chinese}");
    for viewport in [(920.0, 720.0), (620.0, 720.0)] {
        let mut rt = RuneUi::build_app_with_state(AppState::with_backend(
            mock_config(),
            LongUnbrokenErrorBackend {
                message: message.clone(),
            },
        ))
        .headless_runtime(viewport, Env::new(false, 1.0));
        wait_until(&mut rt, Duration::from_secs(3), |state| {
            matches!(state.snapshot, SnapshotState::Error(_))
                && state.connection == ConnectionState::Disconnected
        });
        rt.frame(1.0 / 60.0);
        rt.state.add_toast(ToastKind::Error, &long_url);
        rt.state.add_toast(ToastKind::Error, &long_token);
        rt.state.add_toast(ToastKind::Error, &long_chinese);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("traffic-error").is_some());
        assert!(rt.find("toast-stack").is_some());
        let rendered = format!("{:?}", rt.elements());
        assert!(
            rendered.contains("D5LONGEND"),
            "long error text missing from UI"
        );
        let warnings = rt.overflow_warnings();
        assert!(
            warnings.is_empty(),
            "viewport {viewport:?} overflow warnings: {warnings:?}"
        );
        for element in rt.elements() {
            let is_error_surface = element.key.as_deref() == Some("traffic-error")
                || element.path.starts_with("app-root/toast-stack");
            if is_error_surface {
                let r = element.rect;
                assert!(
                    r[0] >= -0.5 && r[0] + r[2] <= viewport.0 + 0.5,
                    "viewport {viewport:?} {} escaped horizontally: {:?}",
                    element.path,
                    r
                );
            }
        }
    }
}

#[test]
fn loading_and_error_states_are_typed_visible_and_redacted() {
    let mut slow = RuneUi::headless_with_state(AppState::with_backend(
        mock_config(),
        SlowBackend { rows: 8 },
    ));
    slow.frame(0.0);
    assert!(matches!(slow.state.snapshot, SnapshotState::Loading));
    assert!(slow.find("traffic-loading").is_some());
    assert!(slow.find("row-0").is_some());
    wait_for_snapshot(&mut slow, Duration::from_secs(3));
    slow.frame(1.0 / 60.0);
    assert!(slow.find("traffic-ready").is_some());

    let mut error =
        RuneUi::headless_with_state(AppState::with_backend(mock_config(), InitialErrorBackend));
    wait_until(&mut error, Duration::from_secs(3), |state| {
        matches!(state.snapshot, SnapshotState::Error(_))
            && state.connection == ConnectionState::Disconnected
    });
    error.frame(1.0 / 60.0);
    assert!(error.find("traffic-error").is_some());
    let rendered = error.state.diagnostics_copy_text();
    let status = error.state.status_document(crate::RUNE_REV).to_json();
    assert!(!rendered.contains("INITIAL-TOKEN-SECRET"));
    assert!(!rendered.contains("INITIAL-BODY-SECRET"));
    assert!(!status.contains("INITIAL-TOKEN-SECRET"));
    assert!(!status.contains("INITIAL-BODY-SECRET"));
}

#[test]
fn bridge_typed_operations_disconnect_reconnect_cancel_and_repeated_click_are_explicit() {
    let profile = TempProfile::new("ops");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));

    // Refresh then duplicate click is rejected without enqueueing a second op.
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    let submitted_before = rt.state.bridge_stats().commands_submitted;
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.bridge_stats().commands_submitted, submitted_before);
    assert!(rt.state.last_rejection.is_some());
    assert!(rt.state.operation.is_pending());

    // Cancel the in-flight operation; bridge emits typed Cancelled.
    rt.click("cancel-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Cancelled {
                kind: OperationKind::Refresh
            }
        )
    });
    // Cancel again with nothing pending is a typed rejection.
    rt.click("cancel-button");
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.last_rejection.as_ref().unwrap().as_str(),
        BridgeSubmitError::NoOperationInProgress.label()
    );

    // Disconnect: typed state change; commands while disconnected rejected explicitly.
    rt.click("disconnect-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.connection == ConnectionState::Disconnected
    });
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .last_rejection
            .as_ref()
            .unwrap()
            .as_str()
            .contains("未连接")
    );
    rt.click("disconnect-button");
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .last_rejection
            .as_ref()
            .unwrap()
            .as_str()
            .contains("无需重复断开")
    );

    // Reconnect transitions Reconnecting -> Connected with fresh snapshot and typed completion.
    rt.click("reconnect-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    rt.click("reconnect-button");
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .last_rejection
            .as_ref()
            .unwrap()
            .as_str()
            .contains("进行中")
    );
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.connection == ConnectionState::Connected
            && matches!(
                state.operation,
                OperationState::Completed {
                    kind: OperationKind::Reconnect,
                    ..
                }
            )
    });
    let stats = rt.state.bridge_stats();
    assert!(stats.operations_cancelled >= 1);
    assert!(stats.commands_rejected >= 2);
    assert!(stats.reconnects >= 1);
}

#[test]
fn high_frequency_events_are_bounded_coalesced_and_track_peak_through_ui() {
    let profile = TempProfile::new("stress");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.frame(1.0 / 60.0);
    let bridge = rt.state.bridge.as_ref().expect("bridge");
    bridge
        .submit(BridgeCommand::StressEvents { count: 5_000 })
        .expect("stress accepted");
    let deadline = Instant::now() + Duration::from_secs(3);
    while rt.state.bridge_stats().produced < 5_000 {
        rt.frame(1.0 / 60.0);
        assert!(Instant::now() < deadline, "stress events not produced");
        std::thread::sleep(Duration::from_millis(5));
    }
    let stats = rt.state.bridge_stats();
    assert!(stats.coalesced >= 4_000, "coalesced {}", stats.coalesced);
    assert!(
        stats.peak_queue <= 8,
        "peak {} exceeded capacity",
        stats.peak_queue
    );
    assert!(stats.queue_len <= 8);
    assert_eq!(stats.dropped_full, 0, "coalescible metrics should not drop");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.bridge_stats().received > 0 && state.event_count > 0
    });
}

struct SecretFailureBackend {
    drop_marker: Arc<AtomicBool>,
}

impl BridgeBackend for SecretFailureBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Ok(AppSnapshot::empty_loading_placeholder())
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            concat!(
                "Authorization: Bearer TOPSECRET-TOKEN\n",
                "body=BODY-SECRET\n",
                "-----BEGIN PRIVATE KEY-----\n",
                "KEY-SECRET\n",
                "-----END PRIVATE KEY-----"
            ),
        ))
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            concat!(
                "[Peer]\n",
                "PrivateKey = PEER-SECRET\n",
                "PresharedKey = PSK-SECRET\n",
                "Endpoint = peer.invalid:51820\n",
                "token=CLEAR-SECRET"
            ),
        ))
    }
}

impl Drop for SecretFailureBackend {
    fn drop(&mut self) {
        self.drop_marker.store(true, Ordering::SeqCst);
    }
}

#[test]
fn secrets_are_redacted_from_toasts_logs_snapshot_diagnostics_and_status() {
    let secrets = [
        "TOPSECRET-TOKEN",
        "BODY-SECRET",
        "KEY-SECRET",
        "PEER-SECRET",
        "PSK-SECRET",
        "peer.invalid:51820",
        "CLEAR-SECRET",
        "CRASH-TOKEN",
        "CRASH-PEER-KEY",
        "CRASH-PEM",
        "DRAFT-SECRET-BODY",
    ];
    let drop_marker = Arc::new(AtomicBool::new(false));
    let status_path = temp_status_path("redaction");
    let mut config = mock_config();
    config.status_file = Some(status_path.clone());
    let mut state = AppState::with_backend(
        config,
        SecretFailureBackend {
            drop_marker: drop_marker.clone(),
        },
    );
    state.diagnostics.record_crash(
        "crash token=CRASH-TOKEN PrivateKey = CRASH-PEER-KEY\n-----BEGIN PRIVATE KEY-----\nCRASH-PEM\n-----END PRIVATE KEY-----",
    );
    let mut rt = RuneUi::headless_with_state(state);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.state.draft = TextEdit::new("draft token=DRAFT-SECRET-BODY");

    rt.click("refresh-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Failed {
                kind: OperationKind::Refresh,
                ..
            }
        )
    });
    rt.click("danger-clear-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Failed {
                kind: OperationKind::ClearTraffic,
                ..
            }
        )
    });
    rt.click("copy-diagnostics-button");
    let copy = rt.take_copy_request().expect("diagnostics copy request");
    let copied = copy.content().text().to_owned();
    assert!(copied.contains("diagnostics (redacted)"));

    rt.state.write_status_now(crate::RUNE_REV);
    let status = std::fs::read_to_string(&status_path).expect("status file written");
    let summary = rt.state.diagnostics_copy_text();
    let status_doc = rt.state.status_document(crate::RUNE_REV).to_json();
    let combined = format!(
        "{copied}\n{status}\n{summary}\n{status_doc}\n{}\n{}",
        rt.state.diagnostics_summary(),
        rt.state.last_event
    );
    for secret in secrets {
        assert!(
            !combined.contains(secret),
            "secret leaked through diagnostic/status channel: {secret}"
        );
    }
    // The editable draft itself is intentionally displayed to its user, but every
    // secret injected through errors/crash/peer config must also stay out of the UI tree.
    let tree_text = format!("{:?}", rt.elements());
    for secret in &secrets[..10] {
        assert!(
            !tree_text.contains(secret),
            "secret leaked into rendered UI tree: {secret}"
        );
    }
    // Non-sensitive diagnostics and status remain present.
    assert!(status.contains("\"rune_rev\""));
    assert!(status.contains("\"phase\":\"running\""));
    assert!(status.contains("\"draft_bytes\":"));
    assert!(!status.contains("draft_text"));
    assert!(combined.contains("redacted") || combined.contains("REDACTED"));

    let stats = rt.state.stats.clone();
    drop(rt);
    let _ = std::fs::remove_file(&status_path);
    assert!(
        drop_marker.load(Ordering::SeqCst),
        "backend dropped with bridge"
    );
    assert!(
        stats.snapshot(0).tasks_stopped,
        "bridge task stopped on Drop cleanup"
    );
}

#[test]
fn quit_hook_cancels_inflight_operation_joins_bridge_and_is_idempotent() {
    let profile = TempProfile::new("quit");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    rt.click("quit-button");
    // The button queues Shell::Quit; host delivers accepted quit through App::on_quit.
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_eq!(rt.state.lifecycle.quit_cleanup_count, 1);
    assert!(rt.state.lifecycle.bridge_joined);
    assert!(rt.state.lifecycle.bridge_closed);
    assert!(!rt.state.bridge_running());
    assert_eq!(rt.state.lifecycle.phase, Phase::Stopped);
    assert_eq!(rt.state.connection, ConnectionState::Closed);
    assert!(matches!(
        rt.state.operation,
        OperationState::Cancelled {
            kind: OperationKind::Refresh
        }
    ));
    let stats = rt.state.bridge_stats();
    assert_eq!(stats.tasks_started, 1);
    assert!(stats.tasks_stopped);

    // Second cleanup call is idempotent and does not touch the bridge/count again.
    assert!(!lifecycle::force_cleanup(&mut rt.state));
    assert_eq!(rt.state.lifecycle.quit_cleanup_count, 1);

    // Actions while closing/stopped are typed rejections rather than silent no-ops.
    assert!(!rt.state.navigate_to(NavRoute::Setup));
    assert!(
        rt.state
            .last_rejection
            .as_ref()
            .unwrap()
            .as_str()
            .contains("关闭中")
    );
    assert!(!rt.state.toggle_theme());
    assert!(!rt.state.request_refresh());
    assert!(!rt.state.disconnect());
    assert!(!rt.state.reconnect());
    assert!(!rt.state.open_clear_traffic_confirm());
}

#[test]
fn force_cleanup_and_drop_release_backend_and_queue_closes() {
    let marker = Arc::new(AtomicBool::new(false));
    let backend = MockEngineBackend::new(8).with_drop_marker(marker.clone());
    let mut rt = RuneUi::headless_with_state(AppState::with_backend(mock_config(), backend));
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.frame(1.0 / 60.0);
    let queue = rt.state.bridge.as_ref().unwrap().queue().clone();
    let stats = rt.state.stats.clone();
    assert!(lifecycle::force_cleanup(&mut rt.state));
    assert!(
        marker.load(Ordering::SeqCst),
        "runtime owns backend until joined"
    );
    assert!(stats.snapshot(queue.len()).tasks_stopped);
    assert!(queue.is_empty());
    assert!(rt.state.lifecycle.bridge_joined);
    drop(rt);
    assert!(stats.snapshot(0).tasks_stopped);
}

#[test]
fn snapshot_contract_and_typed_bridge_queue_are_bounded() {
    let mut backend = MockEngineBackend::new(12);
    let snapshot = backend.initial_snapshot().expect("snapshot");
    assert_eq!(snapshot.traffic.len(), 12);
    assert!(snapshot.profile.ownership.contains("profile lease"));
    let debug = format!("{snapshot:?}");
    for forbidden in ["private_key", "token", "body", "peer_config"] {
        assert!(
            !debug.to_lowercase().contains(forbidden),
            "{forbidden} in snapshot debug"
        );
    }

    let mut bridge = EngineBridge::start(
        BridgeConfig::default()
            .with_heartbeat_ms(0)
            .with_event_capacity(4),
        MockEngineBackend::new(4),
        None,
    )
    .expect("bridge start");
    let deadline = Instant::now() + Duration::from_secs(3);
    while bridge.state() != ConnectionState::Connected {
        assert!(Instant::now() < deadline, "bridge did not connect");
        std::thread::sleep(Duration::from_millis(5));
    }
    bridge
        .submit(BridgeCommand::StressEvents { count: 10_000 })
        .expect("stress accepted");
    let deadline = Instant::now() + Duration::from_secs(3);
    while bridge.stats().produced < 10_000 {
        assert!(Instant::now() < deadline, "stress events not queued");
        std::thread::sleep(Duration::from_millis(5));
    }
    let stats = bridge.stats();
    assert!(stats.peak_queue <= 4);
    assert!(stats.coalesced > 0);
    let report = bridge.shutdown();
    assert!(report.joined && report.bridge_closed && report.tasks_stopped);
    assert_eq!(report.state, ConnectionState::Closed);
    let err = bridge
        .submit(BridgeCommand::Refresh)
        .expect_err("closed bridge rejects commands");
    assert_eq!(err, BridgeSubmitError::Closed);
}

#[test]
fn typing_and_multiline_chinese_draft_remains_local_only() {
    let profile = TempProfile::new("draft");
    let mut rt = real_headless(&profile, 64);
    rt.frame(0.0);
    rt.click("draft-input");
    rt.frame(1.0 / 60.0);
    let initial_len = rt.state.draft_text().len();
    rt.state.draft = TextEdit::new("多行中文第一行\n第二行 token=DRAFT-SECRET");
    rt.state.write_status_now(crate::RUNE_REV);
    assert!(rt.state.draft_text().len() > initial_len);
    let status = rt.state.status_document(crate::RUNE_REV).to_json();
    assert!(!status.contains("DRAFT-SECRET"));
    assert!(status.contains(&format!("\"draft_bytes\":{}", rt.state.draft_text().len())));
}

fn send_proxy_get(proxy_port: u16, upstream_port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut stream = TcpStream::connect(("127.0.0.1", proxy_port)).expect("connect proxy listener");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let request = format!(
        "GET http://127.0.0.1:{upstream_port}{path} HTTP/1.1\r\nHost: 127.0.0.1:{upstream_port}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .expect("write proxy request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("read proxy response");
    response
}

fn start_upstream(requests: usize) -> (u16, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind upstream");
    let port = listener.local_addr().expect("upstream addr").port();
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let mut stream = stream.expect("accept upstream");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("upstream timeout");
            let mut buf = [0u8; 2048];
            let mut seen = Vec::new();
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                seen.extend_from_slice(&buf[..n]);
                if seen.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            );
            let _ = stream.flush();
        }
    });
    (port, handle)
}

#[test]
fn real_engine_profile_start_query_clear_and_lease_release() {
    let profile = TempProfile::new("real-query");
    let seeded_id = seed_request(
        &profile.db_path(),
        "seed.example",
        "/seed?token=SEED-PATH-TOKEN",
    );
    assert!(seeded_id > 0);
    let status_path = temp_status_path("real-query-status");
    let mut config = profile.config(64);
    let proxy_port = config.proxy_port;
    config.status_file = Some(status_path.clone());
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.traffic.rows.len(),
        1,
        "real SQLite row in traffic state"
    );
    assert_eq!(rt.state.traffic.rows[0].id, seeded_id as u64);
    assert_eq!(rt.state.traffic.rows[0].host, "seed.example");
    assert_eq!(rt.state.traffic.rows[0].path, "/seed?token=SEED-PATH-TOKEN");
    let display = rt.state.traffic.rows[0].display_label();
    assert!(
        display.contains("[REDACTED]") && !display.contains("SEED-PATH-TOKEN"),
        "display path must redact query token: {display}"
    );
    let snapshot = match &rt.state.snapshot {
        SnapshotState::Ready(snapshot) => snapshot.clone(),
        other => panic!("expected ready snapshot, got {other:?}"),
    };
    assert!(!snapshot.sources.is_empty(), "real Sources query populated");
    assert_eq!(snapshot.profile.schema_generation, 1);
    assert!(snapshot.profile.ownership.contains("ProfileLease"));
    assert!(snapshot.capabilities.iter().any(|c| c == "proxy"));
    rt.frame(1.0 / 60.0);
    let tree = format!("{:?}", rt.elements());
    for secret in ["SEED-TOKEN-SECRET", "SEED-BODY-SECRET", "SEED-PATH-TOKEN"] {
        assert!(
            !tree.contains(secret),
            "real engine rendered tree leaked secret: {secret}"
        );
    }
    rt.state.write_status_now(crate::RUNE_REV);
    let status_json = std::fs::read_to_string(&status_path).expect("status file");
    assert!(status_json.contains("\"backend\":\"proxybot-engine\""));
    assert!(status_json.contains("\"backend_error_kind\":null"));
    assert!(!status_json.contains("SEED-TOKEN-SECRET"));
    assert!(!status_json.contains("SEED-BODY-SECRET"));

    // Real profile lease is held while running; real listeners and CA are open.
    match ProfileLease::acquire(&profile.dir) {
        Err(ProfileError::Busy { .. }) => {}
        other => panic!("expected Busy while desktop owns profile, got {other:?}"),
    }
    TcpStream::connect(("127.0.0.1", proxy_port))
        .expect("real explicit proxy listener accepts connections");
    assert!(profile.dir.join("ca.pem").is_file());
    assert!(profile.dir.join("ca.key").is_file());
    assert!(profile.db_path().is_file());
    let conn = Connection::open(profile.db_path()).expect("open db read");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .expect("count requests");
    assert_eq!(count, 1);
    drop(conn);

    // ClearCaptures goes through the real engine worker and SQLite.
    rt.click("danger-clear-button");
    rt.frame(1.0 / 60.0);
    rt.click("confirm-confirm");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        matches!(
            state.operation,
            OperationState::Completed {
                kind: OperationKind::ClearTraffic,
                ..
            }
        )
    });
    assert!(rt.state.traffic.rows.is_empty());
    let conn = Connection::open(profile.db_path()).expect("open db after clear");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .expect("count requests after clear");
    assert_eq!(count, 0, "ClearCaptures must delete SQLite rows");
    drop(conn);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("traffic-empty").is_some());

    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_eq!(rt.state.lifecycle.phase, Phase::Stopped);
    assert!(rt.state.lifecycle.bridge_joined);
    assert!(rt.state.bridge_stats().tasks_stopped);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    let _ = std::fs::remove_file(&status_path);
}

#[test]
fn real_engine_busy_and_schema_errors_are_typed_without_mock_fallback() {
    // Busy: another real owner holds the same profile lock.
    let busy_profile = TempProfile::new("real-busy");
    let busy_status = temp_status_path("real-busy-status");
    let held_lease = ProfileLease::acquire(&busy_profile.dir).expect("external owner lease");
    let mut busy_config = busy_profile.config(64);
    let busy_proxy_port = busy_config.proxy_port;
    busy_config.status_file = Some(busy_status.clone());
    let mut busy = RuneUi::headless_with_state(AppState::new(busy_config));
    let (kind, message) = wait_for_error(&mut busy, Duration::from_secs(5));
    assert_eq!(kind, BackendErrorKind::ProfileBusy);
    assert!(
        message.contains("profile_busy") && message.contains("already in use"),
        "busy error not typed/visible: {message}"
    );
    assert!(matches!(busy.state.snapshot, SnapshotState::Error(_)));
    assert_eq!(busy.state.connection, ConnectionState::Disconnected);
    assert_eq!(busy.state.error_kind, Some(BackendErrorKind::ProfileBusy));
    assert!(!busy_profile.dir.join("history.sqlite").exists());
    assert!(!busy_profile.dir.join("ca.pem").exists());
    let busy_status_json = std::fs::read_to_string(&busy_status).expect("busy status");
    assert!(busy_status_json.contains("\"backend_error_kind\":\"profile_busy\""));
    busy.frame(1.0 / 60.0);
    assert!(busy.find("traffic-error").is_some());

    // Releasing the same profile and reconnecting retries the identical
    // injected profile (no silent profile switch, no mock fallback).
    drop(held_lease);
    busy.click("reconnect-button");
    wait_for_snapshot(&mut busy, Duration::from_secs(10));
    assert_eq!(busy.state.connection, ConnectionState::Connected);
    assert_eq!(busy.state.error_kind, None);
    TcpStream::connect(("127.0.0.1", busy_proxy_port))
        .expect("real listener after reconnect on same profile");
    assert_eq!(
        busy.request_quit(QuitReason::User),
        rune::QuitResponse::Quit
    );
    assert_profile_released_and_listeners_closed(&busy_profile, busy_proxy_port);
    let _ = std::fs::remove_file(&busy_status);

    // Incompatible newer schema: typed before any write/CA/listener work.
    let schema_profile = TempProfile::new("real-schema");
    {
        let conn = Connection::open(schema_profile.db_path()).expect("create schema db");
        conn.execute_batch(
            "CREATE TABLE proxybot_schema_meta (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                generation INTEGER NOT NULL,
                min_reader INTEGER NOT NULL,
                max_writer INTEGER NOT NULL
             );
             INSERT INTO proxybot_schema_meta (id, generation, min_reader, max_writer)
             VALUES (1, 99, 99, 99);",
        )
        .expect("write incompatible schema metadata");
    }
    let schema_status = temp_status_path("real-schema-status");
    let mut schema_config = schema_profile.config(64);
    let schema_proxy_port = schema_config.proxy_port;
    schema_config.status_file = Some(schema_status.clone());
    let mut schema_rt = RuneUi::headless_with_state(AppState::new(schema_config));
    let (kind, message) = wait_for_error(&mut schema_rt, Duration::from_secs(5));
    assert_eq!(kind, BackendErrorKind::ProfileSchema);
    assert!(
        message.contains("profile_schema")
            && (message.contains("newer than supported")
                || message.contains("requires schema reader generation"))
            && message.contains("refusing before any write"),
        "schema error not typed/visible: {message}"
    );
    assert!(!schema_profile.dir.join("ca.pem").exists());
    assert!(!schema_profile.dir.join("ca.key").exists());
    let conn = Connection::open(schema_profile.db_path()).expect("inspect schema db");
    let requests_table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='requests'",
            [],
            |row| row.get(0),
        )
        .expect("inspect requests table");
    assert_eq!(requests_table, 0, "schema rejection must not migrate/write");
    let generation: i64 = conn
        .query_row(
            "SELECT generation FROM proxybot_schema_meta WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .expect("inspect metadata generation");
    assert_eq!(generation, 99);
    drop(conn);
    let schema_status_json = std::fs::read_to_string(&schema_status).expect("schema status");
    assert!(schema_status_json.contains("\"backend_error_kind\":\"profile_schema\""));
    // Lease and ports are released after the rejected open.
    let reacquired =
        ProfileLease::acquire(&schema_profile.dir).expect("lease released after schema error");
    drop(reacquired);
    TcpListener::bind(("127.0.0.1", schema_proxy_port))
        .expect("listener port stays free after schema error");
    let _ = std::fs::remove_file(&schema_status);
    drop(schema_rt);
    drop(busy);
}

#[test]
fn real_engine_busy_reconnect_adopts_worker_event_stream_without_manual_refresh() {
    let profile = TempProfile::new("real-busy-reconnect-events");
    let held_lease = ProfileLease::acquire(&profile.dir).expect("external owner lease");
    let mut config = profile.config(128);
    let proxy_port = config.proxy_port;
    let status_path = temp_status_path("real-busy-reconnect-status");
    config.status_file = Some(status_path.clone());
    let (upstream_port, upstream) = start_upstream(2);
    let mut rt = RuneUi::headless_with_state(AppState::new(config));

    // Initial connection fails Busy; no event stream exists yet.
    let (kind, _) = wait_for_error(&mut rt, Duration::from_secs(5));
    assert_eq!(kind, BackendErrorKind::ProfileBusy);
    assert_eq!(rt.state.connection, ConnectionState::Disconnected);
    let failed_produced = rt.state.bridge_stats().produced;
    let failed_events = rt.state.event_count;

    // Release the same profile and Reconnect through the UI: the backend opens
    // the real engine/runtime and must hand its event stream to the bridge.
    drop(held_lease);
    rt.click("reconnect-button");
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.connection, ConnectionState::Connected);
    assert_eq!(rt.state.error_kind, None);
    assert!(rt.state.bridge_running());
    let connected_produced = rt.state.bridge_stats().produced;
    let connected_events = rt.state.event_count;
    assert!(connected_produced > failed_produced);
    assert!(connected_events > failed_events);

    // A real proxy request must trigger worker metrics + throttled snapshot
    // refresh automatically (no manual refresh click).
    let first_path = "/auto/after-reconnect";
    let response = send_proxy_get(proxy_port, upstream_port, first_path);
    assert!(response.contains("200 OK"), "proxy response: {response}");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state.traffic.rows.iter().any(|row| row.path == first_path)
    });
    rt.frame(1.0 / 60.0);
    let after_first_produced = rt.state.bridge_stats().produced;
    let after_first_events = rt.state.event_count;
    assert!(
        after_first_produced > connected_produced,
        "reconnected event stream must produce bridge metrics: {connected_produced} -> {after_first_produced}"
    );
    assert!(
        after_first_events > connected_events,
        "reconnected event stream must update UI event_count: {connected_events} -> {after_first_events}"
    );
    assert!(
        rt.state.bridge_stats().received > 0,
        "bridge received counters should record drained events"
    );

    // Disconnect/Reconnect on the already-open real engine returns no new
    // event stream (already taken). The bridge must retain the existing
    // receiver rather than overwriting it with None.
    rt.click("disconnect-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.connection == ConnectionState::Disconnected
    });
    rt.click("reconnect-button");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        state.connection == ConnectionState::Connected
            && matches!(
                state.operation,
                OperationState::Completed {
                    kind: OperationKind::Reconnect,
                    ..
                }
            )
    });
    rt.frame(1.0 / 60.0);
    let before_second_produced = rt.state.bridge_stats().produced;
    let before_second_events = rt.state.event_count;
    let second_path = "/auto/after-disconnect-reconnect";
    let response = send_proxy_get(proxy_port, upstream_port, second_path);
    assert!(response.contains("200 OK"), "proxy response: {response}");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state.traffic.rows.iter().any(|row| row.path == second_path)
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.bridge_stats().produced > before_second_produced);
    assert!(rt.state.event_count > before_second_events);
    upstream.join().expect("upstream server");

    // Pending operation is cancelled by quit cleanup; lease/listeners release.
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_eq!(rt.state.lifecycle.phase, Phase::Stopped);
    assert!(rt.state.lifecycle.bridge_joined);
    assert!(rt.state.bridge_stats().tasks_stopped);
    assert!(matches!(
        rt.state.operation,
        OperationState::Cancelled {
            kind: OperationKind::Refresh
        }
    ));
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    let _ = std::fs::remove_file(&status_path);
}

#[test]
fn real_engine_worker_events_capture_refresh_and_queue_backpressure() {
    let profile = TempProfile::new("real-events");
    let mut config = profile.config(256);
    let proxy_port = config.proxy_port;
    let status_path = temp_status_path("real-events-status");
    config.status_file = Some(status_path.clone());
    let (upstream_port, upstream) = start_upstream(61);
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    let initial_produced = rt.state.bridge_stats().produced;
    let initial_events = rt.state.event_count;

    // Single real proxy request -> worker event -> forwarded metric -> throttled
    // snapshot refresh reaches the UI snapshot.
    let started = Instant::now();
    let response = send_proxy_get(proxy_port, upstream_port, "/event/0");
    assert!(response.contains("200 OK"), "proxy response: {response}");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.traffic.rows.iter().any(|row| row.path == "/event/0")
    });
    let first_latency = started.elapsed();
    assert!(
        first_latency < Duration::from_secs(2),
        "real worker event latency too high: {first_latency:?}"
    );

    // Burst of real proxy requests exercises the worker event stream and the
    // bounded/coalescing UI queue under high frequency.
    let mut clients = Vec::new();
    for worker in 0..4u16 {
        let p = proxy_port;
        clients.push(std::thread::spawn(move || {
            for i in 1..=15u16 {
                let index = worker * 15 + i;
                let response = send_proxy_get(p, upstream_port, &format!("/event/{index}"));
                assert!(response.contains("200 OK"), "burst response: {response}");
            }
        }));
    }
    for client in clients {
        client.join().expect("proxy client worker");
    }
    upstream.join().expect("upstream server");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        state.traffic.rows.len() >= 60
            && state.traffic.rows.iter().any(|row| row.path == "/event/59")
    });
    rt.frame(1.0 / 60.0);
    let stats = rt.state.bridge_stats();
    assert!(
        stats.produced > initial_produced,
        "real worker events must produce bridge metrics: {} -> {}",
        initial_produced,
        stats.produced
    );
    assert!(
        stats.coalesced > 0,
        "high-frequency metrics should coalesce: {stats:?}"
    );
    assert!(
        stats.peak_queue <= 8,
        "bridge queue exceeded bounded capacity: {}",
        stats.peak_queue
    );
    assert!(stats.queue_len <= 8);
    assert!(stats.dropped_full <= 8);
    assert!(rt.state.event_count > initial_events);
    assert!(rt.state.bridge_running());
    // Manual snapshot refresh updates the global Sources summary after capture.
    rt.state.request_traffic_refresh();
    rt.state.request_refresh();
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        matches!(
            state.operation,
            OperationState::Completed {
                kind: OperationKind::Refresh,
                ..
            }
        ) && state.traffic.loaded_once
            && !state.traffic.loading
    });
    rt.frame(1.0 / 60.0);
    let snapshot = match &rt.state.snapshot {
        SnapshotState::Ready(snapshot) => snapshot,
        other => panic!("expected ready snapshot, got {other:?}"),
    };
    assert!(
        snapshot
            .sources
            .iter()
            .any(|source| source.source_type == "local_proxy"),
        "sources snapshot after manual refresh: {:?}",
        snapshot.sources
    );

    // Real ClearCaptures empties both SQLite and the UI snapshot.
    rt.state.request_clear_traffic();
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        matches!(
            state.operation,
            OperationState::Completed {
                kind: OperationKind::ClearTraffic,
                ..
            }
        )
    });
    assert!(rt.state.traffic.rows.is_empty());
    let conn = Connection::open(profile.db_path()).expect("open db");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM requests", [], |row| row.get(0))
        .expect("count requests");
    assert_eq!(count, 0);
    drop(conn);
    rt.state.write_status_now(crate::RUNE_REV);
    let status = std::fs::read_to_string(&status_path).expect("status after events");
    assert!(status.contains("\"backend\":\"proxybot-engine\""));
    let _ = std::fs::remove_file(&status_path);
    drop(rt);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
}

#[test]
fn real_engine_drop_and_cancelled_operation_cleanup_releases_resources() {
    let profile = TempProfile::new("real-drop");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.bridge_running());

    // Cancel an in-flight refresh, then Drop the headless runtime (no quit hook).
    rt.click("refresh-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.operation.is_pending());
    rt.click("cancel-button");
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Cancelled {
                kind: OperationKind::Refresh
            }
        )
    });
    let stats = rt.state.stats.clone();
    let queue = rt.state.bridge.as_ref().expect("bridge").queue().clone();
    drop(rt);
    assert!(
        stats.snapshot(queue.len()).tasks_stopped,
        "bridge/backend worker stopped on Drop"
    );
    assert_eq!(stats.snapshot(queue.len()).tasks_started, 1);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
}

#[test]
fn d4_traffic_filter_pagination_parity_with_core_fixture_and_narrow_window() {
    let profile = TempProfile::new("d4-filters");
    let (fixtures, special_id) = seed_d4_traffic_fixture(&profile);
    let mut config = profile.config(128);
    config.traffic_page_limit = 5;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.traffic.rows.len(), 5, "first bounded page");
    assert_eq!(rt.state.traffic.total, fixtures.len() as u64);
    assert!(rt.state.traffic.next_cursor.is_some());
    let expected_all = expected_traffic_ids(&fixtures, &TrafficFilter::default());
    assert_eq!(
        rt.state
            .traffic
            .rows
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        expected_all[..5],
        "first page newest-first (ts desc, id desc)"
    );
    assert_eq!(rt.state.traffic.rows[0].id, special_id);
    assert!(rt.find("traffic-ready").is_some());
    for key in [
        "traffic-filter-q",
        "traffic-filter-host",
        "traffic-filter-path",
        "traffic-filter-app",
        "traffic-filter-method",
        "traffic-filter-status",
        "traffic-filter-source",
        "traffic-apply-filter",
        "traffic-reset-filter",
        "traffic-refresh-button",
        "traffic-load-older-button",
        "traffic-pause-toggle",
        "traffic-export-har-button",
        "row-0",
        "rows-scroll",
    ] {
        assert!(rt.find(key).is_some(), "missing D4 keyed element {key}");
    }
    // Label includes method/status/host/path/source/protocol/time/error columns.
    let label = rt.state.traffic.rows[0].display_label();
    for part in [
        "POST",
        "500",
        "api.example.test",
        "[REDACTED]",
        "gateway",
        "https",
        "321ms",
        "error=",
    ] {
        assert!(label.contains(part), "row label {label:?} missing {part}");
    }
    assert!(
        !label.contains("D4-PATH-SECRET"),
        "summary display redacts path token"
    );

    let all_ids = collect_all_ui_pages(&mut rt);
    assert_eq!(
        all_ids, expected_all,
        "full pagination no duplicate/omission"
    );
    let unique: std::collections::HashSet<u64> = all_ids.iter().copied().collect();
    assert_eq!(unique.len(), all_ids.len(), "pagination dedupes ids");
    assert!(rt.state.traffic.next_cursor.is_none());

    let filters = vec![
        TrafficFilter {
            q: "api.example".into(),
            ..Default::default()
        },
        TrafficFilter {
            host: "api.example.test".into(),
            ..Default::default()
        },
        TrafficFilter {
            path: "items".into(),
            ..Default::default()
        },
        TrafficFilter {
            app: "WeChat".into(),
            ..Default::default()
        },
        TrafficFilter {
            method: "post".into(),
            ..Default::default()
        },
        TrafficFilter {
            status: "4".into(),
            ..Default::default()
        },
        TrafficFilter {
            source: "gateway".into(),
            ..Default::default()
        },
        TrafficFilter {
            q: "items".into(),
            method: "GET".into(),
            status: "2xx".into(),
            source: "local_proxy".into(),
            ..Default::default()
        },
        TrafficFilter {
            path: "items".into(),
            q: "api.example".into(),
            ..Default::default()
        },
    ];
    for filter in &filters {
        set_filter_draft(&mut rt, filter);
        rt.click("traffic-apply-filter");
        rt.frame(1.0 / 60.0);
        // Initial apply is an explicit filter generation reset; wait for the
        // bounded pages and compare to the shared core predicate reference.
        wait_traffic_idle(&mut rt, Duration::from_secs(10));
        let ui_ids = collect_all_ui_pages(&mut rt);
        let expected = expected_traffic_ids(&fixtures, filter);
        assert_eq!(
            ui_ids, expected,
            "filter {filter:?} mismatch vs core fixture"
        );
        let unique: std::collections::HashSet<u64> = ui_ids.iter().copied().collect();
        assert_eq!(
            unique.len(),
            ui_ids.len(),
            "filter {filter:?} duplicate rows"
        );
    }

    // Empty filter result state.
    set_filter_draft(
        &mut rt,
        &TrafficFilter {
            q: "definitely-no-such-traffic-xyz".into(),
            ..Default::default()
        },
    );
    rt.click("traffic-apply-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.traffic.rows.is_empty());
    assert!(rt.find("traffic-empty").is_some());
    // Reset filter restores rows and clears sensitive detail/export state.
    rt.click("traffic-reset-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.traffic.rows.is_empty());

    // Narrow window keeps filters, controls and virtual rows usable.
    rt.set_viewport((640.0, 520.0), 1.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    for key in [
        "traffic-filter-q",
        "traffic-apply-filter",
        "traffic-refresh-button",
        "traffic-load-older-button",
        "traffic-page-scroll",
        "rows-scroll",
        "row-0",
    ] {
        assert!(rt.find(key).is_some(), "narrow window missing {key}");
    }
    // Narrow Traffic is an outer scroll document with an explicit-height row
    // viewport. Scroll the outer page instead of assuming every section fits
    // at once (toasts can temporarily shrink the visible region further).
    let (scroll_x, scroll_y) = rt
        .find("traffic-page-scroll")
        .expect("outer traffic scroll geometry");
    rt.pointer_move(scroll_x, scroll_y);
    let before = rt
        .scroll_offset_f64("traffic-page-scroll")
        .expect("outer scroll metrics")
        .1;
    rt.wheel(scroll_x, scroll_y, -100.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let after_query_scroll = rt
        .scroll_offset_f64("traffic-page-scroll")
        .expect("outer scroll metrics")
        .1;
    assert!(
        after_query_scroll > before,
        "narrow outer page did not scroll: {before} -> {after_query_scroll}"
    );
    rt.click("traffic-filter-q");
    rt.frame(1.0 / 60.0);
    // The unified product logo header is slightly taller; scroll a little
    // further so the reset control stays fully inside the narrow viewport.
    rt.wheel(scroll_x, scroll_y, -140.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.click("traffic-reset-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    rt.set_viewport((920.0, 720.0), 1.0);
    rt.frame(1.0 / 60.0);

    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, rt.state.config.proxy_port);
}

#[test]
fn d4_traffic_detail_ws_tls_export_curl_and_sensitive_cleanup() {
    let profile = TempProfile::new("d4-detail");
    let (_fixtures, special_id) = seed_d4_traffic_fixture(&profile);
    let mut config = profile.config(128);
    config.traffic_page_limit = 20;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.traffic.rows[0].id, special_id);
    // Summary/tree before selecting detail must not expose headers/body/path secrets.
    let tree_before = format!("{:?}", rt.elements());
    for secret in [
        "D4-HEADER-SECRET",
        "D4-BODY-SECRET",
        "D4-RESP-SECRET",
        "D4-WS-SECRET",
        "D4-ERROR-SECRET",
        "D4-PATH-SECRET",
    ] {
        assert!(
            !tree_before.contains(secret),
            "ordinary summary tree leaked {secret}"
        );
    }
    let status_before = rt.state.status_document(crate::RUNE_REV).to_json();
    let diagnostics_before = rt.state.diagnostics_copy_text();
    for secret in [
        "D4-HEADER-SECRET",
        "D4-BODY-SECRET",
        "D4-RESP-SECRET",
        "D4-WS-SECRET",
        "D4-ERROR-SECRET",
        "D4-PATH-SECRET",
    ] {
        assert!(!status_before.contains(secret));
        assert!(!diagnostics_before.contains(secret));
    }

    rt.click("row-0");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state.traffic.detail().is_some()
    });
    rt.frame(1.0 / 60.0);
    let detail = rt
        .state
        .traffic
        .detail()
        .cloned()
        .expect("selected detail loaded");
    assert_eq!(detail.id, special_id);
    assert_eq!(detail.sni, "api.example.test");
    assert_eq!(detail.duration_ms, Some(321));
    assert_eq!(detail.req_body_state, "complete");
    assert!(
        detail
            .req_headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("authorization")
                && value.contains("D4-HEADER-SECRET"))
    );
    assert!(
        detail
            .req_body
            .as_ref()
            .is_some_and(|body| body.text.contains("D4-BODY-SECRET"))
    );
    let response_body = detail
        .resp_body
        .as_ref()
        .expect("large response body must be loaded");
    assert_eq!(response_body.size, 30_014);
    assert_eq!(response_body.text.len(), response_body.size);
    assert!(response_body.text.starts_with("D4-RESP-SECRET"));
    assert!(!response_body.ui_truncated);
    assert!(!response_body.truncated);
    assert_eq!(detail.req_headers.len(), 144);
    assert!(
        detail
            .req_headers
            .iter()
            .any(|(name, value)| name == "x-full-header"
                && value.len() > 5_000
                && value.ends_with("D4-HEADER-TAIL"))
    );
    assert!(!detail.truncated_by_ui);
    assert!(
        detail
            .error
            .as_deref()
            .unwrap_or("")
            .contains("D4-ERROR-SECRET")
    );
    assert!(!detail.ws_frames.is_empty(), "WS frames loaded on demand");
    assert!(
        detail
            .ws_frames
            .iter()
            .any(|frame| frame.payload.contains("D4-WS-SECRET"))
    );
    assert!(
        !detail.tls_hosts.is_empty(),
        "TLS attempts loaded on demand"
    );
    assert!(
        detail
            .tls_hosts
            .iter()
            .any(|tls| tls.host == "api.example.test" && tls.attempts >= 1)
    );
    for key in [
        "traffic-detail",
        "traffic-detail-scroll",
        "detail-summary",
        "detail-meta",
        "detail-tls",
        "detail-ws-frames",
        "detail-req-headers",
        "detail-req-body",
        "detail-resp-headers",
        "detail-resp-body",
        "copy-curl-button",
        "detail-close-button",
    ] {
        assert!(rt.find(key).is_some(), "detail missing {key}");
    }
    let tree_detail = format!("{:?}", rt.elements());
    assert!(tree_detail.contains("D4-HEADER-SECRET"));
    assert!(tree_detail.contains("D4-HEADER-TAIL"));
    assert!(tree_detail.contains("D4-RESP-SECRET"));

    // Explicit detail/export content must never enter ordinary status/diagnostics/toasts.
    rt.state.write_status_now(crate::RUNE_REV);
    let status = rt.state.status_document(crate::RUNE_REV).to_json();
    let diagnostics = rt.state.diagnostics_copy_text();
    let combined = format!(
        "{status}\n{diagnostics}\n{}\n{}",
        rt.state.diagnostics_summary(),
        rt.state.last_event
    );
    for secret in [
        "D4-HEADER-SECRET",
        "D4-HEADER-TAIL",
        "D4-BODY-SECRET",
        "D4-RESP-SECRET",
        "D4-WS-SECRET",
        "D4-ERROR-SECRET",
        "D4-PATH-SECRET",
    ] {
        assert!(
            !combined.contains(secret),
            "sensitive value leaked into status/diagnostics/toast/log: {secret}"
        );
    }
    assert!(status.contains("\"traffic_detail_cache_entries\":1"));

    // Explicit cURL copy uses Lite-compatible POSIX quoting; no log/status leak.
    rt.click("copy-curl-button");
    let curl_copy = rt.take_copy_request().expect("cURL copy request");
    let command = curl_copy.content().text().to_owned();
    assert!(
        command.starts_with("'curl' '--globoff' '--request' 'POST' '--url' 'https://api.example.test/ws?token=D4-PATH-SECRET'"),
        "curl command prefix: {command}"
    );
    assert!(command.contains("--header"));
    assert!(command.contains("--data-raw"));
    assert!(command.contains("D4-HEADER-SECRET"));
    assert!(
        command.contains("'\\''"),
        "single quotes shell-quoted: {command}"
    );
    assert!(
        !rt.state
            .status_document(crate::RUNE_REV)
            .to_json()
            .contains("D4-HEADER-SECRET")
    );
    assert!(!rt.state.diagnostics_copy_text().contains("D4-BODY-SECRET"));

    // Pure cURL fail-closed boundaries (truncated body, Host mismatch, bad shell).
    let mut truncated = detail.clone();
    if let Some(body) = truncated.req_body.as_mut() {
        body.ui_truncated = true;
    }
    assert!(crate::traffic::build_curl_command(&truncated, "sh").is_err());
    let mut bad_host = detail.clone();
    bad_host
        .req_headers
        .push(("Host".into(), "evil.example:8080".into()));
    assert!(crate::traffic::build_curl_command(&bad_host, "sh").is_err());
    assert!(crate::traffic::build_curl_command(&detail, "powershell").is_err());

    // Closing detail clears the bounded cache and rendered sensitive content.
    rt.click("detail-close-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.traffic.detail().is_none());
    assert_eq!(rt.state.traffic.detail_cache.len(), 0);
    let tree_closed = format!("{:?}", rt.elements());
    for secret in [
        "D4-HEADER-SECRET",
        "D4-HEADER-TAIL",
        "D4-BODY-SECRET",
        "D4-RESP-SECRET",
        "D4-WS-SECRET",
        "D4-ERROR-SECRET",
        "D4-PATH-SECRET",
    ] {
        assert!(
            !tree_closed.contains(secret),
            "closed detail tree retained sensitive {secret}"
        );
    }

    // Explicit HAR export: bounded engine/Lite HAR writer, visible only in explicit
    // export panel, never in status/diagnostics/logs; copy requires explicit click.
    rt.click("traffic-export-har-button");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        state.traffic.export.is_some() || state.traffic.export_error.is_some()
    });
    rt.frame(1.0 / 60.0);
    let export = rt.state.traffic.export.clone().expect("HAR export result");
    assert_eq!(export.format, "har");
    assert!(export.content.starts_with("{\"log\":"));
    assert!(export.bytes <= crate::traffic::HAR_EXPORT_MAX_BYTES);
    assert!(export.summary.exported >= 1);
    assert!(rt.find("traffic-export-panel").is_some());
    assert!(rt.find("traffic-export-summary").is_some());
    assert!(rt.find("traffic-copy-har-button").is_some());
    let status_export = rt.state.status_document(crate::RUNE_REV).to_json();
    let diagnostics_export = rt.state.diagnostics_copy_text();
    for secret in [
        "D4-HEADER-SECRET",
        "D4-BODY-SECRET",
        "D4-WS-SECRET",
        "D4-ERROR-SECRET",
    ] {
        assert!(!status_export.contains(secret));
        assert!(!diagnostics_export.contains(secret));
    }
    assert!(status_export.contains("\"traffic_export_active\":true"));
    rt.click("traffic-copy-har-button");
    let har_copy = rt.take_copy_request().expect("HAR copy request");
    assert_eq!(har_copy.content().text(), export.content);

    // Path post-filter cannot be represented in Engine/Lite HAR ListFilter: explicit
    // typed rejection, and changing filter clears detail/cache/export.
    set_filter_draft(
        &mut rt,
        &TrafficFilter {
            path: "/v1".into(),
            ..Default::default()
        },
    );
    rt.click("traffic-apply-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    assert!(rt.state.traffic.export.is_none());
    rt.click("traffic-export-har-button");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        state.traffic.export_error.is_some()
    });
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state
            .traffic
            .export_error
            .as_ref()
            .is_some_and(|error| error.as_str().contains("path post-filter"))
    );
    assert!(rt.find("traffic-export-error").is_some());
    rt.click("traffic-reset-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, rt.state.config.proxy_port);
}

#[test]
fn d4_traffic_live_filter_pause_gap_and_concurrent_pagination() {
    let profile = TempProfile::new("d4-live-filter");
    let (_fixtures, _) = seed_d4_traffic_fixture(&profile);
    let mut config = profile.config(128);
    config.traffic_page_limit = 5;
    let proxy_port = config.proxy_port;
    let (upstream_port, upstream) = start_upstream(4);
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));

    // Filter to a new live path only.
    set_filter_draft(
        &mut rt,
        &TrafficFilter {
            q: "d4-live".into(),
            ..Default::default()
        },
    );
    rt.click("traffic-apply-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    assert!(rt.state.traffic.rows.is_empty());
    let base_produced = rt.state.bridge_stats().produced;
    let base_events = rt.state.event_count;

    // Non-matching real proxy request is filtered out; matching request appears
    // automatically via worker event without manual refresh.
    let response = send_proxy_get(proxy_port, upstream_port, "/other");
    assert!(response.contains("200 OK"), "proxy response: {response}");
    let response = send_proxy_get(proxy_port, upstream_port, "/d4-live/first");
    assert!(response.contains("200 OK"), "proxy response: {response}");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .traffic
            .rows
            .iter()
            .any(|row| row.path == "/d4-live/first")
    });
    rt.frame(1.0 / 60.0);
    assert!(rt.state.traffic.live_inserted >= 1);
    assert!(
        rt.state.traffic.live_filtered >= 1,
        "non-matching live event counted as filtered: {:?}",
        rt.state.traffic.counters()
    );
    let stats = rt.state.bridge_stats();
    assert!(stats.produced > base_produced);
    assert!(rt.state.event_count > base_events);

    // Pause UI updates freezes the view while capture continues; live events are
    // counted as pending, not claimed as stopped capture.
    rt.click("traffic-pause-toggle");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.traffic.paused);
    let response = send_proxy_get(proxy_port, upstream_port, "/d4-live/second");
    assert!(response.contains("200 OK"), "proxy response: {response}");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state.traffic.pending_live >= 1
    });
    rt.frame(1.0 / 60.0);
    assert!(
        !rt.state
            .traffic
            .rows
            .iter()
            .any(|row| row.path == "/d4-live/second"),
        "paused view must not show frozen-out live row"
    );
    let paused_tree = format!("{:?}", rt.elements());
    assert!(paused_tree.contains("视图已冻结"));
    assert!(paused_tree.contains("捕获仍在继续") || paused_tree.contains("捕获继续"));
    assert!(!paused_tree.contains("停止捕获"));

    rt.click("traffic-pause-toggle");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.traffic.paused);
    assert_eq!(rt.state.traffic.pending_live, 0);
    assert!(
        rt.state
            .traffic
            .rows
            .iter()
            .any(|row| row.path == "/d4-live/second"),
        "resume refreshes to backfill missed live row"
    );

    // Explicit stream gap marker + manual refresh backfill.
    let _ = rt
        .state
        .apply_bridge_event(BridgeEvent::TrafficLive(TrafficLiveBatch::lagged(2)));
    rt.frame(1.0 / 60.0);
    assert!(rt.state.traffic.stream_gap);
    assert!(format!("{:?}", rt.elements()).contains("缺口"));
    rt.click("traffic-refresh-button");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.traffic.stream_gap);

    // Concurrent pagination + live event: older page load and live insert must
    // both land ordered and deduplicated.
    rt.click("traffic-reset-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(10));
    assert_eq!(rt.state.traffic.rows.len(), 5);
    let cursor_before = rt.state.traffic.next_cursor.clone();
    assert!(cursor_before.is_some());
    let client = {
        let p = proxy_port;
        std::thread::spawn(move || send_proxy_get(p, upstream_port, "/d4-live/concurrent"))
    };
    rt.click("traffic-load-older-button");
    let concurrency_deadline = Instant::now() + Duration::from_secs(10);
    while !client.is_finished() || rt.state.traffic.loading_older {
        rt.frame(1.0 / 60.0);
        assert!(
            Instant::now() < concurrency_deadline,
            "concurrent pagination timeout"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let response = client.join().expect("concurrent proxy client");
    assert!(response.contains("200 OK"));
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        !state.traffic.loading
            && !state.traffic.loading_older
            && state
                .traffic
                .rows
                .iter()
                .any(|row| row.path == "/d4-live/concurrent")
    });
    rt.frame(1.0 / 60.0);
    let ids: Vec<u64> = rt.state.traffic.rows.iter().map(|row| row.id).collect();
    let unique: std::collections::HashSet<u64> = ids.iter().copied().collect();
    assert_eq!(
        unique.len(),
        ids.len(),
        "no duplicate rows after concurrent merge"
    );
    assert!(
        ids.len() >= 10,
        "older page loaded alongside live row: {}",
        ids.len()
    );
    let ordered = rt.state.traffic.rows.windows(2).all(|pair| {
        pair[0].ts_ms > pair[1].ts_ms || (pair[0].ts_ms == pair[1].ts_ms && pair[0].id > pair[1].id)
    });
    assert!(ordered, "rows remain newest-first ordered");
    upstream.join().expect("upstream server");
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
}

#[test]
fn d4_traffic_state_rules_cache_bounds_and_live_batch_merge() {
    let mut state = TrafficUiState::new(3, 2);
    let req = state
        .prepare_query(TrafficQueryKind::Initial, None)
        .expect("initial query");
    assert_eq!(req.limit, 2);
    let stale = TrafficQueryResponse {
        request_id: req.request_id,
        generation: req.generation + 1,
        kind: TrafficQueryKind::Initial,
        filter: req.filter.clone(),
        data: Some(TrafficQueryData {
            rows: Vec::new(),
            next_cursor: None,
            total: 0,
            total_exact: true,
            scan_limited: false,
        }),
        error: None,
    };
    assert!(!state.apply_query_response(stale));
    assert_eq!(state.stale_responses, 1);
    let row = |id: u64, ts: i64| TrafficRow {
        id,
        ts_ms: ts,
        time_label: String::new(),
        method: "GET".into(),
        status: Some(200),
        host: "example.test".into(),
        path: format!("/{id}"),
        source: "local_proxy".into(),
        protocol: "http".into(),
        duration_ms: Some(1),
        error: None,
        app: String::new(),
        client_ip: "127.0.0.1".into(),
        identity_source: "unknown".into(),
        confidence: "unknown".into(),
    };
    let initial = TrafficQueryResponse {
        request_id: req.request_id,
        generation: req.generation,
        kind: TrafficQueryKind::Initial,
        filter: req.filter,
        data: Some(TrafficQueryData {
            rows: vec![row(3, 300), row(2, 200)],
            next_cursor: Some("200:2".into()),
            total: 3,
            total_exact: true,
            scan_limited: false,
        }),
        error: None,
    };
    assert!(state.apply_query_response(initial));
    assert_eq!(
        state.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![3, 2]
    );
    let older = state
        .prepare_query(TrafficQueryKind::Older, None)
        .expect("older query");
    assert_eq!(older.cursor.as_deref(), Some("200:2"));
    let older_resp = TrafficQueryResponse {
        request_id: older.request_id,
        generation: older.generation,
        kind: TrafficQueryKind::Older,
        filter: older.filter,
        data: Some(TrafficQueryData {
            rows: vec![row(2, 200), row(1, 100)],
            next_cursor: None,
            total: 3,
            total_exact: true,
            scan_limited: false,
        }),
        error: None,
    };
    assert!(state.apply_query_response(older_resp));
    assert_eq!(
        state.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    // Live batch inserts newest row, dedupes, and bounds loaded rows to max_rows.
    let batch = TrafficLiveBatch::single(row(4, 400));
    let outcome = state.apply_live_batch(batch);
    assert_eq!(outcome.inserted, 1);
    assert_eq!(
        state.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![4, 3, 2]
    );
    assert!(state.live_overflow >= 1);
    assert!(state.stream_gap);
    assert_eq!(
        state
            .apply_live_batch(TrafficLiveBatch::single(row(3, 300)))
            .duplicates,
        1
    );
    assert_eq!(state.rows.len(), 3);
    state.set_paused(true);
    let outcome = state.apply_live_batch(TrafficLiveBatch::single(row(5, 500)));
    assert_eq!(outcome.pending_while_paused, 1);
    assert!(state.rows.iter().all(|r| r.id != 5));
    state.set_paused(false);
    assert_eq!(state.pending_live, 0);
    assert!(state.pending_snapshot_refresh);
    // TrafficLiveBatch merge bounds rows and records overflow.
    let mut merged = TrafficLiveBatch::default();
    for index in 0..(MAX_TRAFFIC_LIVE_BATCH_ROWS + 20) {
        merged.merge_from(TrafficLiveBatch::single(row(
            index as u64 + 100,
            1_000 + index as i64,
        )));
    }
    assert_eq!(merged.rows.len(), MAX_TRAFFIC_LIVE_BATCH_ROWS);
    assert_eq!(merged.overflow, 20);

    // Bounded detail cache evicts by entries and byte cap; clear releases content.
    let profile = TempProfile::new("d4-cache");
    let (fixtures, _) = seed_d4_traffic_fixture(&profile);
    let _ = fixtures;
    // Build a detail-like view via helper fixture query? Use minimal synthetic details
    // constructed from core DTOs to exercise cache bounds without UI.
    let base = crate::traffic::TrafficDetailView::from_engine(
        &proxybot_core::RequestDetail {
            summary: RequestSummary {
                id: 1,
                ts: 1,
                client_ip: None,
                source_type: "local_proxy".into(),
                peer_ip: None,
                device_id: None,
                connection_id: None,
                identity_source: "unknown".into(),
                confidence: "unknown".into(),
                scheme: "http".into(),
                method: "GET".into(),
                host: "cache.test".into(),
                path: "/".into(),
                status: Some(200),
                duration_ms: None,
                app: None,
                app_source: None,
                content_type: None,
                resp_size: None,
            },
            req_headers: Vec::new(),
            req_body: None,
            req_body_state: "none".into(),
            resp_headers: Vec::new(),
            resp_body: None,
            error: None,
        },
        &[],
        &[],
        &[],
    );
    let mut cache = crate::traffic::TrafficDetailCache::new();
    for id in 1..=(DETAIL_CACHE_MAX_ENTRIES as u64 + 3) {
        let mut detail = base.clone();
        detail.id = id;
        assert!(cache.insert(id, detail));
    }
    assert!(cache.len() <= DETAIL_CACHE_MAX_ENTRIES);
    assert!(cache.bytes() <= DETAIL_CACHE_MAX_BYTES);
    assert!(cache.insertions() >= DETAIL_CACHE_MAX_ENTRIES as u64);
    assert!(cache.evictions() >= 3);
    cache.clear();
    assert_eq!(cache.len(), 0);
    assert_eq!(cache.bytes(), 0);
}

#[test]
fn d4_traffic_100k_history_filter_scroll_cache_and_continuous_events_are_bounded() {
    let profile = TempProfile::new("d4-100k");
    seed_many_requests(&profile.db_path(), 100_000);
    let mut config = profile.config(1_000);
    config.traffic_page_limit = 200;
    let proxy_port = config.proxy_port;
    let started = Instant::now();
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(20));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.traffic.total, 100_000);
    assert_eq!(rt.state.traffic.rows.len(), 200);
    assert!(rt.state.traffic.next_cursor.is_some());

    // Filter switch over 100k history is bounded and responsive.
    let filter_started = Instant::now();
    set_filter_draft(
        &mut rt,
        &TrafficFilter {
            host: "api.fixture.invalid".into(),
            method: "POST".into(),
            status: "2".into(),
            ..Default::default()
        },
    );
    rt.click("traffic-apply-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(15));
    rt.frame(1.0 / 60.0);
    let filter_ms = filter_started.elapsed().as_millis();
    assert!(filter_ms < 10_000, "100k filter took {filter_ms}ms");
    assert!(rt.state.traffic.rows.len() <= 200);
    assert!(
        rt.state
            .traffic
            .rows
            .iter()
            .all(|row| row.host == "api.fixture.invalid"
                && row.method == "POST"
                && row.status == Some(200))
    );

    // Load older pages up to the configured bounded loaded-row cap.
    rt.click("traffic-reset-filter");
    wait_traffic_idle(&mut rt, Duration::from_secs(15));
    for _ in 0..8 {
        if rt.state.traffic.rows.len() >= 1_000 || rt.state.traffic.next_cursor.is_none() {
            break;
        }
        rt.click("traffic-load-older-button");
        rt.frame(1.0 / 60.0);
        wait_traffic_idle(&mut rt, Duration::from_secs(15));
    }
    assert!(rt.state.traffic.rows.len() <= 1_000);
    assert!(rt.state.traffic.rows.len() > 200);
    // Detail cache stays bounded and clears on close (before scrolling away
    // from row-0 in the virtual list).
    rt.click("row-0");
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state.traffic.detail().is_some()
    });
    assert!(rt.state.traffic.counters().cache_entries <= DETAIL_CACHE_MAX_ENTRIES as u64);
    assert!(rt.state.traffic.counters().cache_bytes <= DETAIL_CACHE_MAX_BYTES as u64);
    rt.click("detail-close-button");
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.traffic.detail_cache.len(), 0);

    // Virtual-list scroll keeps mounted rows bounded.
    let (x, y) = rt.find("rows-scroll").expect("rows-scroll geometry");
    rt.pointer_move(x, y);
    for _ in 0..60 {
        rt.pointer_move(x, y);
        rt.wheel(x, y, -300.0);
        rt.frame(1.0 / 60.0);
    }
    let mounted = rt
        .elements()
        .iter()
        .filter(|element| {
            element
                .key
                .as_deref()
                .is_some_and(|key| key.starts_with("row-"))
        })
        .count();
    assert!(mounted > 0 && mounted <= 64, "mounted rows {mounted}");

    // Continuous real events while the UI polls stay bounded/ordered/deduped.
    let (upstream_port, upstream) = start_upstream(20);
    let client = {
        let p = proxy_port;
        std::thread::spawn(move || {
            for index in 0..20 {
                let response = send_proxy_get(p, upstream_port, &format!("/load/{index}"));
                assert!(response.contains("200 OK"));
            }
        })
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    while !client.is_finished() {
        rt.frame(1.0 / 60.0);
        assert!(Instant::now() < deadline, "continuous events timeout");
        std::thread::sleep(Duration::from_millis(1));
    }
    client.join().expect("continuous client");
    upstream.join().expect("upstream");
    wait_until(&mut rt, Duration::from_secs(10), |state| {
        state.traffic.rows.iter().any(|row| row.path == "/load/19")
            || state.traffic.live_filtered > 0
    });
    rt.frame(1.0 / 60.0);
    let counters = rt.state.traffic.counters();
    assert!(counters.loaded_rows <= 1_000);
    assert!(counters.live_received >= 20);
    assert!(counters.cache_bytes <= DETAIL_CACHE_MAX_BYTES as u64);
    let ids: Vec<u64> = rt.state.traffic.rows.iter().map(|row| row.id).collect();
    let unique: std::collections::HashSet<u64> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len(), "100k/live rows deduplicated");
    let rss_kb = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if rss_kb > 0 {
        assert!(rss_kb < 1_500_000, "test process RSS bounded: {rss_kb} KiB");
    }
    let total_ms = started.elapsed().as_millis();
    eprintln!(
        "D4_100K_BENCH device={} arch={} filter_ms={} total_ms={} loaded_rows={} mounted_rows={} cache_entries={} cache_bytes={} rss_kb={} live_received={} live_inserted={} overflow={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        filter_ms,
        total_ms,
        rt.state.traffic.rows.len(),
        mounted,
        counters.cache_entries,
        counters.cache_bytes,
        rss_kb,
        counters.live_received,
        counters.live_inserted,
        counters.live_overflow
    );
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
}

#[allow(dead_code)]
fn _env_anchor(_: Env) {}

#[test]
fn headless_wizard_first_open_prompt_modal_and_page_entries() {
    let profile = TempProfile::new("guide");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.click("nav-home");
    rt.frame(1.0 / 60.0);

    for key in [
        "guide-button",
        "guide-prompt",
        "guide-prompt-open",
        "guide-prompt-dismiss",
        "guide-prompt-proxy",
        "guide-prompt-ca",
        "guide-prompt-gateway",
        "page-home",
        "nav-home",
        "nav-devices",
        "nav-activity",
        "nav-rules",
        "nav-settings",
        "nav-advanced",
    ] {
        assert!(rt.find(key).is_some(), "missing first-open key {key}");
    }
    let initial_tree = format!("{:?}", rt.elements());
    assert!(
        initial_tree.contains(&format!(":{proxy_port}")),
        "first-open prompt did not render the real dynamic proxy port {proxy_port}"
    );
    assert!(
        initial_tree.contains("选定目标后按四步完成")
            || initial_tree.contains("选择目标后，产品会自动决定接入方式"),
        "first-open Home did not explain the goal-based flow"
    );

    // First-open prompt opens the four-step wizard, not the legacy long guide.
    rt.click("guide-prompt-open");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.wizard_open);
    for key in [
        "wizard-modal",
        "wizard-title",
        "wizard-close-button",
        "wizard-summary",
        "wizard-devices",
        "wizard-device-android",
        "wizard-device-ios",
        "wizard-device-macos",
        "wizard-device-windows",
        "wizard-http-step-1",
        "wizard-http-step-2",
        "wizard-http-step-3",
        "wizard-http-step-4",
        "wizard-http-step-1-title",
        "wizard-http-step-2-title",
        "wizard-sensitive-notice",
        "wizard-scroll",
        "wizard-footer",
        "wizard-pause",
        "wizard-retry",
    ] {
        assert!(rt.find(key).is_some(), "missing wizard key {key}");
    }
    let wizard_tree = format!("{:?}", rt.elements());
    for expected in [
        "目标：调试网页/App 请求",
        "第 1/4 步",
        "准备证书/连接配置",
        "设置设备",
        "测试连接",
        "停止并恢复",
    ] {
        assert!(wizard_tree.contains(expected), "wizard missing {expected}");
    }
    for forbidden in [
        "使用指南",
        "Traffic / Devices / Gateway / Setup",
        "外部 GPL-3.0 sing-box",
        "ProxyBot 不下载、不捆绑、不分发 sing-box",
        "需要 root/管理员权限、TUN/pf",
        "PROXYBOT_LAN_IP",
        "sing-box",
        "LaunchDaemon",
        "sudo",
    ] {
        assert!(
            !wizard_tree.contains(forbidden),
            "wizard leaked forbidden text {forbidden:?}"
        );
    }

    // Escape closes the wizard without dismissing the first-open prompt.
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open, "wizard did not close on Escape");
    assert!(rt.find("wizard-modal").is_none());
    assert!(rt.find("guide-prompt").is_some());

    rt.click("guide-prompt-dismiss");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.guide_prompt_dismissed);
    assert!(rt.find("guide-prompt").is_none());
    assert!(rt.find("guide-button").is_some());

    // Header entry remains available after dismissing the prompt.
    rt.click("guide-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("wizard-modal").is_some());
    rt.click("wizard-close-button");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
    assert!(!rt.state.guide_open);

    rt.click("nav-settings");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("guide-entry-settings").is_some());
    assert!(rt.find("guide-entry-settings-text").is_some());
    assert!(rt.find("guide-entry-open-button").is_some());
    rt.click("guide-entry-open-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("wizard-modal").is_some());
    rt.click("wizard-close-button");
    rt.frame(1.0 / 60.0);

    rt.click("nav-advanced");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("guide-entry-gateway").is_some());
    assert!(rt.find("guide-entry-open-button").is_some());
    rt.click("guide-entry-open-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("wizard-modal").is_some());
    rt.click("wizard-footer-close-button");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
}

#[test]
fn headless_wizard_narrow_window_readable_and_closed_wizard_does_not_block_core_controls() {
    let profile = TempProfile::new("guide-narrow");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.set_viewport((620.0, 720.0), 1.0);
    rt.click("nav-home");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    // Closed wizard/prompt must leave core navigation usable.
    for key in [
        "guide-button",
        "guide-prompt",
        "nav-home",
        "nav-activity",
        "nav-devices",
        "nav-settings",
        "nav-advanced",
        "page-home",
        "refresh-button",
        "disconnect-button",
        "reconnect-button",
    ] {
        assert!(rt.find(key).is_some(), "narrow shell missing {key}");
    }
    assert!(rt.find("wizard-modal").is_none());
    assert!(!rt.state.wizard_open);

    rt.click("guide-button");
    rt.frame(1.0 / 60.0);
    assert!(rt.state.wizard_open);
    assert!(rt.find("wizard-modal").is_some());
    assert!(rt.find("wizard-scroll").is_some());
    let narrow_tree = format!("{:?}", rt.elements());
    for text in [
        "开始使用 · HTTP 代理",
        "准备证书/连接配置",
        "设置设备",
        "测试连接",
        "停止并恢复",
    ] {
        assert!(narrow_tree.contains(text), "narrow wizard missing {text}");
    }
    rt.click("wizard-close-button");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
    assert!(rt.find("wizard-modal").is_none());
}

#[test]
fn headless_wizard_renders_live_setup_ca_page_url_when_setup_reports_one() {
    let profile = TempProfile::new("guide-setup-live");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut state = AppState::with_backend(config, MockEngineBackend::new(0));
    state.d5_setup.apply_setup(&proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: profile.dir.display().to_string(),
        passthrough_path: profile
            .dir
            .join("rules/passthrough.txt")
            .display()
            .to_string(),
        gateway_supported: true,
        lan_ip: "192.168.3.207".into(),
        quic_policy: "block".into(),
        proxy_port,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        ca_url: "http://192.168.3.207:18090/ca.crt".into(),
        ca_page_url: "http://192.168.3.207:18090/".into(),
        gateway_active: false,
    });
    state.product_goal = Some(crate::product::UserGoal::DebugWebRequests);
    state.wizard = Some(crate::wizard::WizardState::new(
        crate::product::UserGoal::DebugWebRequests,
        crate::product::AccessMode::HttpProxy,
    ));
    state.wizard_open = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let tree = format!("{:?}", rt.elements());
    assert!(tree.contains("192.168.3.207"));
    assert!(tree.contains("http://192.168.3.207:18090/"));
    assert!(!tree.contains("198.18.0.1"));
    assert!(tree.contains("证书页面尚未就绪") == false);
    assert!(rt.find("wizard-http-step-1").is_some());
    assert!(rt.find("wizard-http-step-1-line-1").is_some());
}

#[test]
fn headless_settings_and_wizard_share_reachable_lan_and_ca_urls() {
    let profile = TempProfile::new("lan-shared");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut state = AppState::with_backend(config, MockEngineBackend::new(0));
    let mut snapshot = AppSnapshot::empty_loading_placeholder();
    snapshot.setup.lan_hint = "192.168.3.207".into();
    snapshot.setup.proxy_port = proxy_port;
    snapshot.setup.ca_port = 18090;
    snapshot.profile.label = "profile".into();
    state.snapshot = SnapshotState::Ready(Box::new(snapshot));
    state.d5_setup.apply_setup(&proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: profile.dir.display().to_string(),
        passthrough_path: profile
            .dir
            .join("rules/passthrough.txt")
            .display()
            .to_string(),
        gateway_supported: true,
        lan_ip: "192.168.3.207".into(),
        quic_policy: "block".into(),
        proxy_port,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        ca_url: "http://192.168.3.207:18090/ca.crt".into(),
        ca_page_url: "http://192.168.3.207:18090/".into(),
        gateway_active: false,
    });
    state.route = NavRoute::Setup;
    state.guide_prompt_dismissed = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let setup_tree = format!("{:?}", rt.elements());
    assert!(setup_tree.contains("192.168.3.207"));
    assert!(setup_tree.contains("http://192.168.3.207:18090/"));
    assert!(!setup_tree.contains("198.18.0.1"));
    assert!(rt.find("setup-ports").is_some());
    assert!(rt.find("d5-ca-summary").is_some());
    assert!(rt.find("setup-ca-qr-panel").is_some());
    assert!(rt.find("setup-ca-qr-image").is_some());
    assert!(rt.find("setup-ca-qr-instructions").is_some());
    assert!(rt.find("settings-open-advanced").is_some());
    assert!(rt.find("diagnostics-card").is_none());
    assert!(setup_tree.contains("扫码先打开公开 CA 页面"));
    assert!(setup_tree.contains("下载公开 CA 证书（ca.crt）"));
    assert!(setup_tree.contains("手动安装"));

    // Home first-open prompt uses the same reachable LAN endpoint.
    rt.state.route = NavRoute::Home;
    rt.state.guide_prompt_dismissed = false;
    rt.state.guide_open = false;
    rt.state.wizard_open = false;
    rt.frame(1.0 / 60.0);
    let prompt_tree = format!("{:?}", rt.elements());
    assert!(prompt_tree.contains(&format!("192.168.3.207:{proxy_port}")));
    assert!(prompt_tree.contains("证书页面：http://192.168.3.207:18090/"));
    assert!(!prompt_tree.contains("198.18.0.1"));

    // Wizard modal uses the exact same LAN IP and CA URL from real setup.
    rt.state.wizard = Some(crate::wizard::WizardState::new(
        crate::product::UserGoal::DebugWebRequests,
        crate::product::AccessMode::HttpProxy,
    ));
    rt.state.wizard_open = true;
    rt.frame(1.0 / 60.0);
    let wizard_tree = format!("{:?}", rt.elements());
    assert!(wizard_tree.contains(&format!("192.168.3.207:{proxy_port}")));
    assert!(wizard_tree.contains("http://192.168.3.207:18090/"));
    assert!(wizard_tree.contains("完整地址：192.168.3.207:"));
    assert!(!wizard_tree.contains("198.18.0.1"));
}

#[test]
fn headless_no_reachable_lan_is_honest_and_never_shows_tun_198_18_as_phone_address() {
    let profile = TempProfile::new("lan-none");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut state = AppState::with_backend(config, MockEngineBackend::new(0));
    let mut snapshot = AppSnapshot::empty_loading_placeholder();
    snapshot.setup.lan_hint = "198.18.0.1".into();
    snapshot.setup.proxy_port = proxy_port;
    snapshot.setup.ca_port = 18090;
    snapshot.profile.label = "profile".into();
    state.snapshot = SnapshotState::Ready(Box::new(snapshot));
    state.d5_setup.apply_setup(&proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: profile.dir.display().to_string(),
        passthrough_path: profile
            .dir
            .join("rules/passthrough.txt")
            .display()
            .to_string(),
        gateway_supported: true,
        lan_ip: "198.18.0.1".into(),
        quic_policy: "block".into(),
        proxy_port,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        ca_url: "http://198.18.0.1:18090/ca.crt".into(),
        ca_page_url: "http://198.18.0.1:18090/".into(),
        gateway_active: false,
    });
    state.route = NavRoute::Setup;
    state.guide_prompt_dismissed = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let setup_tree = format!("{:?}", rt.elements());
    assert!(rt.find("setup-lan-hint").is_some());
    assert!(rt.find("d5-ca-lan-hint").is_some());
    assert!(rt.find("setup-ca-qr-unavailable").is_some());
    assert!(rt.find("setup-ca-qr-image").is_none());
    assert!(setup_tree.contains("未检测到可用局域网地址"));
    assert!(!setup_tree.contains("PROXYBOT_LAN_IP"));
    assert!(!setup_tree.contains("198.18.0.1"));
    assert!(!setup_tree.contains("http://:18090"));
    let ca_summary = rt
        .find("d5-ca-summary")
        .map(|element| format!("{element:?}"))
        .unwrap_or_default();
    assert!(!ca_summary.contains("198.18.0.1"));

    rt.state.route = NavRoute::Traffic;
    rt.state.guide_prompt_dismissed = false;
    rt.state.guide_open = false;
    rt.frame(1.0 / 60.0);
    let prompt_tree = format!("{:?}", rt.elements());
    assert!(prompt_tree.contains("等待局域网地址"));
    assert!(prompt_tree.contains("证书页面尚未就绪"));
    assert!(!prompt_tree.contains("198.18.0.1"));

    rt.state.wizard = Some(crate::wizard::WizardState::new(
        crate::product::UserGoal::DebugWebRequests,
        crate::product::AccessMode::HttpProxy,
    ));
    rt.state.wizard_open = true;
    rt.frame(1.0 / 60.0);
    let wizard_tree = format!("{:?}", rt.elements());
    assert!(wizard_tree.contains("没有找到可用的局域网地址"));
    assert!(!wizard_tree.contains("PROXYBOT_LAN_IP"));
    assert!(!wizard_tree.contains("198.18.0.1"));
    assert!(rt.find("wizard-http-step-3").is_some());
    assert!(rt.find("setup-ca-qr-unavailable").is_none());
}

#[test]
fn headless_public_ca_qr_requires_backend_bound_page_url_and_never_encodes_direct_ca_crt() {
    let profile = TempProfile::new("public-ca-qr-unbound");
    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut state = AppState::with_backend(config, MockEngineBackend::new(0));
    state.d5_setup.apply_setup(&proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: profile.dir.display().to_string(),
        passthrough_path: profile
            .dir
            .join("rules/passthrough.txt")
            .display()
            .to_string(),
        gateway_supported: true,
        lan_ip: "192.168.3.207".into(),
        quic_policy: "block".into(),
        proxy_port,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        // Port is non-zero but the backend has not reported a real bound page
        // URL yet: MIN-65 gating requires an honest unavailable QR state.
        ca_url: String::new(),
        ca_page_url: String::new(),
        gateway_active: false,
    });
    state.route = NavRoute::Setup;
    state.guide_prompt_dismissed = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let setup_tree = format!("{:?}", rt.elements());
    assert!(rt.find("setup-ca-qr-panel").is_some());
    assert!(rt.find("setup-ca-qr-unavailable").is_some());
    assert!(rt.find("setup-ca-qr-image").is_none());
    assert!(setup_tree.contains("尚未报告真实绑定的公开 CA 页面 URL"));
    assert!(setup_tree.contains("暂不可用原因"));
    assert!(!setup_tree.contains("http://192.168.3.207:18090/"));

    // The wizard shows the honest "certificate page not ready" state and
    // never fabricates a bound CA page URL.
    rt.state.wizard = Some(crate::wizard::WizardState::new(
        crate::product::UserGoal::DebugWebRequests,
        crate::product::AccessMode::HttpProxy,
    ));
    rt.state.wizard_open = true;
    rt.frame(1.0 / 60.0);
    let wizard_tree = format!("{:?}", rt.elements());
    assert!(rt.find("wizard-http-step-1").is_some());
    assert!(wizard_tree.contains("证书页面尚未就绪"));
    assert!(!wizard_tree.contains("http://192.168.3.207:18090/"));
}

#[test]
fn headless_gateway_ui_separates_wifi_only_singbox_and_advanced_wireguard() {
    let state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    let mut state = state;
    state.route = NavRoute::Gateway;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    for key in [
        "gateway-wifi-card",
        "gateway-wifi-title",
        "gateway-wifi-prerequisites",
        "gateway-wifi-availability",
        "gateway-wifi-doctor-overall",
        "gateway-wifi-fallback",
        "gateway-wifi-controls",
        "d5-gateway-refresh",
        "d5-gateway-start-singbox",
        "d5-gateway-stop-singbox",
        "gateway-wireguard-advanced-card",
        "gateway-wireguard-advanced-title",
        "gateway-wireguard-advanced-note",
        "gateway-wireguard-doctor-overall",
        "gateway-wireguard-doctor-fallback",
        "gateway-wireguard-advanced-controls",
        "d5-gateway-start-wireguard",
        "d5-gateway-stop-wireguard",
    ] {
        assert!(rt.find(key).is_some(), "gateway split UI missing {key}");
    }
    let tree = format!("{:?}", rt.elements());
    for text in [
        "普通网关（Wi‑Fi-only）：SingBox 透明网关",
        "技术说明：局域网透明网关使用应用内置的网关运行组件",
        "随安装包提供并校验",
        "无需用户另行安装外部程序",
        "高级/开发者 opt-in：WireGuard RC",
        "WireGuard 客户端",
        "VPN",
        "不属于普通 Wi‑Fi-only 网关主流程",
        "只读 doctor（SingBox/TUN/pf）",
        "只读 doctor（WireGuard VPN opt-in）",
        "不会启动/停止网关",
        "不会启动/停止、提权或输出密钥",
        "回退 HTTP 代理",
    ] {
        assert!(tree.contains(text), "gateway split UI missing {text}");
    }
    let wifi_pos = tree.find("gateway-wifi-card").expect("wifi card");
    let wireguard_pos = tree
        .find("gateway-wireguard-advanced-card")
        .expect("wireguard advanced card");
    assert!(
        wifi_pos < wireguard_pos,
        "ordinary Wi-Fi-only gateway must precede advanced WireGuard"
    );
    assert!(!tree.contains("设备开启 WireGuard VPN 后访问"));
}

#[test]
fn headless_gateway_doctor_cards_show_same_source_statuses_and_honest_failure() {
    use crate::doctor::{GatewayDoctorStatus, test_report};
    let singbox_report = test_report(
        TransportId::SingBox,
        GatewayDoctorStatus::Blocked,
        &[
            ("privileges", GatewayDoctorStatus::Blocked),
            (
                "singbox_version_compatibility",
                GatewayDoctorStatus::Unknown,
            ),
            ("launchd_service", GatewayDoctorStatus::Warning),
            ("backend_selection", GatewayDoctorStatus::Info),
        ],
    );
    let wireguard_report = test_report(
        TransportId::WireGuard,
        GatewayDoctorStatus::Unknown,
        &[
            ("wireguard_prerequisites", GatewayDoctorStatus::Unknown),
            ("privileges", GatewayDoctorStatus::Ok),
        ],
    );
    let mut state = AppState::with_backend(
        mock_config(),
        MockEngineBackend::new(0)
            .with_gateway_doctor(TransportId::SingBox, Ok(singbox_report.clone()))
            .with_gateway_doctor(TransportId::WireGuard, Ok(wireguard_report.clone())),
    );
    state.route = NavRoute::Gateway;
    state
        .d5_gateway
        .apply_doctor(TransportId::SingBox, &singbox_report);
    state
        .d5_gateway
        .apply_doctor(TransportId::WireGuard, &wireguard_report);
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    for key in [
        "gateway-wifi-doctor-overall",
        "gateway-wifi-doctor-check-box",
        "gateway-wifi-doctor-check-privileges",
        "gateway-wifi-doctor-check-singbox_version_compatibility",
        "gateway-wifi-doctor-check-launchd_service",
        "gateway-wireguard-doctor-overall",
        "gateway-wireguard-doctor-check-wireguard_prerequisites",
        "gateway-wireguard-doctor-fallback",
    ] {
        assert!(rt.find(key).is_some(), "doctor UI missing {key}");
    }
    let tree = format!("{:?}", rt.elements());
    for text in [
        "只读 doctor（SingBox/TUN/pf）：doctor overall=BLOCKED · effective=singbox",
        "[BLOCKED] title privileges (privileges) — detail privileges",
        "[UNKNOWN] title singbox_version_compatibility",
        "[WARN] title launchd_service",
        "只读 doctor（WireGuard VPN opt-in）：doctor overall=UNKNOWN · effective=wireguard",
        "[UNKNOWN] title wireguard_prerequisites",
        "可用性：未就绪",
        "回退 HTTP 代理",
    ] {
        assert!(tree.contains(text), "doctor UI missing text {text}");
    }
    assert!(!tree.contains("doctor overall=OK"));
    assert!(!tree.contains("可用性：doctor overall=OK"));
    assert!(tree.find("gateway-wifi-card") < tree.find("gateway-wireguard-advanced-card"));

    // Honest failure: stale reports are cleared and the card points to fallback.
    let mut failed = AppState::with_backend(
        mock_config(),
        MockEngineBackend::new(0)
            .with_gateway_doctor(
                TransportId::SingBox,
                Err("doctor backend failed: token=SHOULD_BE_REDACTED".into()),
            )
            .with_gateway_doctor(TransportId::WireGuard, Err("doctor backend offline".into())),
    );
    failed.route = NavRoute::Gateway;
    failed.d5_gateway.apply_doctor_error(
        TransportId::SingBox,
        "doctor backend failed: token=[REDACTED]",
    );
    failed
        .d5_gateway
        .apply_doctor_error(TransportId::WireGuard, "doctor backend offline");
    let mut rt = RuneUi::headless_with_state(failed);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let tree = format!("{:?}", rt.elements());
    assert!(tree.contains("可用性：doctor 查询失败/不可用（已脱敏）："));
    assert!(tree.contains("doctor 查询失败（已脱敏）："));
    assert!(
        tree.matches("可用性：doctor 查询失败/不可用（已脱敏）：")
            .count()
            >= 2,
        "both cards should show honest doctor failure: {tree}"
    );
    assert!(tree.contains("不可视为就绪"));
    assert!(tree.contains("回退 HTTP 代理"));
    assert!(!tree.contains("doctor overall=OK"));
    assert!(!tree.contains("可用性：doctor overall=OK"));
}

#[test]
fn headless_setup_marks_wireguard_peers_as_advanced_opt_in() {
    let profile = TempProfile::new("setup-wg-advanced");
    let mut state = AppState::with_backend(profile.config(64), MockEngineBackend::new(0));
    state.route = NavRoute::Gateway;
    state.guide_prompt_dismissed = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let tree = format!("{:?}", rt.elements());
    assert!(rt.find("d5-peer-advanced-note").is_some());
    assert!(tree.contains("WireGuard 客户端"));
    assert!(tree.contains("WireGuard peers"));
    assert!(rt.find("d5-peer-card").is_some());
}

#[test]
fn real_engine_proxy_port_conflict_reports_error_cleanup_and_retry() {
    let profile = TempProfile::new("real-proxy-conflict");
    let status_path = temp_status_path("real-proxy-conflict-status");
    let mut config = profile.config(64);
    let proxy_port = config.proxy_port;
    config.status_file = Some(status_path.clone());
    let blocker = TcpListener::bind(("127.0.0.1", proxy_port)).expect("occupy proxy port");
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    let (kind, message) = wait_for_error(&mut rt, Duration::from_secs(5));
    assert_eq!(kind, BackendErrorKind::Runtime);
    assert!(
        message.contains("capture runtime start failed")
            && message.contains("already in use")
            && message.contains("explicit proxy"),
        "proxy bind error not typed/readable: {message}"
    );
    assert!(matches!(rt.state.snapshot, SnapshotState::Error(_)));
    assert_eq!(rt.state.connection, ConnectionState::Disconnected);
    assert_eq!(rt.state.error_kind, Some(BackendErrorKind::Runtime));
    rt.frame(1.0 / 60.0);
    assert!(rt.find("traffic-error").is_some());
    let status_json = std::fs::read_to_string(&status_path).expect("proxy conflict status");
    assert!(status_json.contains("\"backend_error_kind\":\"runtime_error\""));
    // No lingering startup resources/listeners; blocker still owns the port.
    assert!(
        ProfileLease::acquire(&profile.dir).is_ok(),
        "profile lease must be released after startup failure"
    );
    drop(blocker);
    rt.click("reconnect-button");
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    assert_eq!(rt.state.connection, ConnectionState::Connected);
    assert_eq!(rt.state.error_kind, None);
    TcpStream::connect(("127.0.0.1", proxy_port))
        .expect("real proxy listener after retry with free port");
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    let _ = std::fs::remove_file(&status_path);
}

#[test]
fn real_engine_publishes_desktop_profile_and_shares_ca_history_rules_with_lite() {
    let profile = TempProfile::new("shared-profile");
    // Simulate a profile first created by Lite (or any previous owner): CA,
    // history row and canonical shared rules already exist.
    seed_request(&profile.db_path(), "shared.test", "/shared/history");
    let ca = proxybot_engine::runtime::ca::load_or_create(&profile.dir).unwrap();
    let fingerprint = ca.fingerprint_sha256().unwrap();
    let custom_rules = "apps:\n  - app: Shared\n    domains:\n      - shared.test\n";
    std::fs::create_dir_all(profile.dir.join("rules")).unwrap();
    std::fs::write(profile.dir.join("rules/apps.yaml"), custom_rules).unwrap();
    let ca_pem_before = std::fs::read(profile.dir.join("ca.pem")).unwrap();
    let ca_key_before = std::fs::read(profile.dir.join("ca.key")).unwrap();

    let mut config = profile.config(64);
    let proxy_port = config.proxy_port;
    config.initial_route = NavRoute::Gateway;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);

    let snapshot = match &rt.state.snapshot {
        SnapshotState::Ready(snapshot) => snapshot,
        other => panic!("expected ready snapshot, got {other:?}"),
    };
    assert_eq!(
        snapshot.profile.path,
        std::fs::canonicalize(&profile.dir)
            .unwrap()
            .display()
            .to_string()
    );
    assert_eq!(snapshot.profile.ca_fingerprint_sha256, fingerprint);
    assert_eq!(snapshot.setup.proxy_port, proxy_port);
    let tree = format!("{:?}", rt.elements());
    assert!(
        tree.contains(&fingerprint),
        "Setup must report CA fingerprint"
    );
    assert!(
        tree.contains("profile path="),
        "Setup must report profile path"
    );
    assert!(rt.find("setup-profile-identity").is_some());

    // Desktop publishes v2 discovery without a fake web UI URL.
    let discovery =
        std::fs::read_to_string(profile.dir.join("profile.json")).expect("profile.json");
    assert!(discovery.contains("\"discovery_version\":2"), "{discovery}");
    assert!(discovery.contains("\"client\":\"desktop\""), "{discovery}");
    assert!(
        discovery.contains(&format!("\"ca_fingerprint_sha256\":\"{fingerprint}\"")),
        "{discovery}"
    );
    assert!(discovery.contains("\"ui_url\":\"\""), "{discovery}");
    assert!(
        discovery.contains(&format!(
            "\"ports\":{{\"proxy\":{proxy_port},\"transparent\":"
        )),
        "{discovery}"
    );
    assert!(discovery.contains("\"web\":0"), "{discovery}");
    assert!(discovery.contains("\"ca\":0"), "{discovery}");
    assert!(
        discovery.contains("\"capabilities\":[\"proxy\""),
        "{discovery}"
    );
    assert!(!discovery.contains("\"web_ui\""), "{discovery}");

    // Third-party concurrent owner sees Desktop and the same public CA.
    let busy = ProfileLease::acquire(&profile.dir).unwrap_err();
    match &busy {
        ProfileError::Busy {
            occupant: Some(meta),
            ..
        } => {
            assert_eq!(meta.client, proxybot_engine::ProfileClient::Desktop);
            assert_eq!(
                meta.ca_fingerprint_sha256.as_deref(),
                Some(fingerprint.as_str())
            );
        }
        other => panic!("expected validated Desktop occupant, got {other:?}"),
    }
    let busy_text = busy.to_string();
    assert!(busy_text.contains("ProxyBot Desktop"), "{busy_text}");
    assert!(!busy_text.contains("Existing Lite UI"), "{busy_text}");

    // Desktop reads the shared history and leaves shared rules/CA untouched.
    wait_until(&mut rt, Duration::from_secs(5), |state| {
        state
            .traffic
            .rows
            .iter()
            .any(|row| row.path == "/shared/history")
    });
    assert_eq!(
        std::fs::read_to_string(profile.dir.join("rules/apps.yaml")).unwrap(),
        custom_rules
    );
    assert!(!profile.dir.join("rules/rules.yaml").exists());
    assert_eq!(
        std::fs::read(profile.dir.join("ca.pem")).unwrap(),
        ca_pem_before
    );
    assert_eq!(
        std::fs::read(profile.dir.join("ca.key")).unwrap(),
        ca_key_before
    );

    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    assert!(
        !profile.dir.join("profile.json").exists(),
        "clean Desktop shutdown removes its discovery metadata"
    );
    drop(rt);

    // Sequential switch back to Lite: same CA/history/rules, no key copy.
    let lease = Arc::new(ProfileLease::acquire(&profile.dir).unwrap());
    let engine = Engine::open_with_profile(
        &profile.db_path(),
        proxybot_engine::EngineConfig::new("min92-lite-after-desktop"),
        lease.clone(),
    )
    .unwrap();
    let proxybot_core::QueryResponse::Requests(page) = engine
        .query(proxybot_core::Query::ListRequests {
            filter: proxybot_core::ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected requests page");
    };
    assert!(page.items.iter().any(|item| item.path == "/shared/history"));
    assert_eq!(
        proxybot_engine::runtime::ca::load_or_create(&profile.dir)
            .unwrap()
            .fingerprint_sha256()
            .unwrap(),
        fingerprint
    );
    assert_eq!(
        std::fs::read(profile.dir.join("ca.key")).unwrap(),
        ca_key_before
    );
    assert_eq!(
        proxybot_engine::Rules::load_or_default(&proxybot_engine::profile_rules_path(&profile.dir))
            .classify("api.shared.test"),
        Some(("Shared".into(), "rule"))
    );
    let _ = engine.shutdown();
    let _ = engine.join();
    drop(engine);
    drop(lease);
}

#[test]
fn real_engine_busy_on_lite_owner_reports_client_and_ui_url() {
    let profile = TempProfile::new("busy-lite-owner");
    let ca = proxybot_engine::runtime::ca::load_or_create(&profile.dir).unwrap();
    let fingerprint = ca.fingerprint_sha256().unwrap();
    let lease = ProfileLease::acquire(&profile.dir).unwrap();
    let metadata = proxybot_engine::ProfileMetadata::for_lease(
        &lease,
        "min92-lite-owner",
        proxybot_engine::CURRENT_SCHEMA,
        [
            proxybot_engine::ProfileCapability::Proxy,
            proxybot_engine::ProfileCapability::Transparent,
            proxybot_engine::ProfileCapability::TlsMitm,
            proxybot_engine::ProfileCapability::WebUi,
            proxybot_engine::ProfileCapability::DeviceCaPage,
        ],
        proxybot_engine::ProfilePorts {
            proxy: 8088,
            transparent: 8089,
            web: 8899,
            ca: 8090,
        },
        "http://127.0.0.1:8899",
    )
    .with_client(proxybot_engine::ProfileClient::Lite)
    .with_ca_fingerprint(fingerprint.clone());
    lease.publish(metadata).unwrap();
    let discovery_before = std::fs::read(profile.dir.join("profile.json")).unwrap();

    let config = profile.config(64);
    let proxy_port = config.proxy_port;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    let (kind, message) = wait_for_error(&mut rt, Duration::from_secs(5));
    assert_eq!(kind, BackendErrorKind::ProfileBusy);
    assert!(message.contains("ProxyBot Lite"), "{message}");
    assert!(message.contains("http://127.0.0.1:8899"), "{message}");
    assert!(message.contains("--data-dir"), "{message}");
    assert!(!profile.dir.join("history.sqlite").exists());
    assert!(!profile.dir.join("rules/apps.yaml").exists());
    assert_eq!(
        std::fs::read(profile.dir.join("profile.json")).unwrap(),
        discovery_before
    );

    // After the Lite owner stops, Desktop reconnects to the same profile and
    // reuses the same CA without regenerating it.
    drop(lease);
    rt.click("reconnect-button");
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    let snapshot = match &rt.state.snapshot {
        SnapshotState::Ready(snapshot) => snapshot,
        other => panic!("expected ready snapshot, got {other:?}"),
    };
    assert_eq!(snapshot.profile.ca_fingerprint_sha256, fingerprint);
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    let _ = std::fs::remove_file(profile.dir.join("profile.json"));
}

#[test]
fn real_engine_migrates_legacy_desktop_rules_and_shows_profile_notice() {
    let profile = TempProfile::new("rules-migration");
    std::fs::create_dir_all(profile.dir.join("rules")).unwrap();
    let custom = "apps:\n  - app: OldDesktop\n    domains:\n      - old-desktop.test\n";
    std::fs::write(profile.dir.join("rules/rules.yaml"), custom).unwrap();
    let mut config = profile.config(64);
    let proxy_port = config.proxy_port;
    config.initial_route = NavRoute::Gateway;
    let mut rt = RuneUi::headless_with_state(AppState::new(config));
    wait_for_snapshot(&mut rt, Duration::from_secs(10));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        std::fs::read_to_string(profile.dir.join("rules/apps.yaml")).unwrap(),
        custom
    );
    assert!(!profile.dir.join("rules/rules.yaml").exists());
    let snapshot = match &rt.state.snapshot {
        SnapshotState::Ready(snapshot) => snapshot,
        other => panic!("expected ready snapshot, got {other:?}"),
    };
    assert!(
        snapshot
            .profile
            .notices
            .iter()
            .any(|notice| notice.contains("legacy Desktop rules migrated"))
    );
    assert!(rt.find("setup-profile-notice-0").is_some());
    assert_eq!(rt.request_quit(QuitReason::User), rune::QuitResponse::Quit);
    assert_profile_released_and_listeners_closed(&profile, proxy_port);
    let _ = std::fs::remove_file(profile.dir.join("profile.json"));
}

#[test]
fn home_goal_selection_opens_automatic_mode_wizard() {
    let profile = TempProfile::new("goal-select");
    let mut config = profile.config(64);
    config.initial_route = NavRoute::Home;
    let mut rt =
        RuneUi::headless_with_state(AppState::with_backend(config, MockEngineBackend::new(0)));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("page-home").is_some());
    for key in [
        "goal-debug-web",
        "goal-whole-device",
        "goal-cross-network",
        "home-mode",
        "home-goal-card",
    ] {
        assert!(rt.find(key).is_some(), "home missing {key}");
    }

    // Debugging web/app requests always selects explicit HTTP proxy.
    rt.click("goal-debug-web");
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.product_goal,
        Some(crate::product::UserGoal::DebugWebRequests)
    );
    assert_eq!(rt.state.product_mode, crate::product::AccessMode::HttpProxy);
    assert!(rt.state.wizard_open);
    assert!(rt.find("wizard-modal").is_some());
    assert!(rt.find("wizard-http-step-1").is_some());
    let wizard_tree = format!("{:?}", rt.elements());
    for expected in [
        "目标：调试网页/App 请求",
        "当前方式：HTTP 代理",
        "准备证书/连接配置",
        "设置设备",
        "测试连接",
        "停止并恢复",
    ] {
        assert!(
            tree_contains(&wizard_tree, expected),
            "wizard missing {expected}"
        );
    }
    for forbidden in [
        "sing-box",
        "PROXYBOT_",
        "LaunchDaemon",
        "sudo",
        "TUN/pf",
        "confirmed",
        "inferred",
        "Setup",
        "Gateway",
        "Traffic",
    ] {
        assert!(
            !wizard_tree.contains(forbidden),
            "wizard leaked forbidden text {forbidden:?}"
        );
    }
    // Closing the wizard leaves the selected goal visible on Home.
    rt.click("wizard-close-button");
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
    let home_tree = format!("{:?}", rt.elements());
    assert!(home_tree.contains("HTTP 代理"));
    assert!(rt.find("home-mode").is_some());
}

#[test]
fn home_primary_stop_waits_for_real_disconnect_before_showing_stopped() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    state.route = NavRoute::Home;
    // Simulate a packaged, verified runtime so Home reports Connected from the
    // real mock backend connection rather than "install incomplete".
    state.runtime_ready = true;
    let mut rt = RuneUi::headless_with_state(state);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.connection == crate::bridge::ConnectionState::Connected
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let overview = rt.state.product_overview();
    assert_eq!(overview.status, crate::product::UserStatus::Connected);
    assert_eq!(
        overview.primary_action,
        crate::product::UserAction::StopAndRestore
    );
    assert!(rt.find("product-primary-stop").is_some());

    rt.click("product-primary-stop");
    // Stopped is only reported after the backend's real Disconnected event
    // (the mock backend confirms stop synchronously, so the event is already
    // processed within this click's frame).
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.product_stopped
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.connection,
        crate::bridge::ConnectionState::Disconnected
    );
    let overview = rt.state.product_overview();
    assert_eq!(overview.status, crate::product::UserStatus::Stopped);
    assert_eq!(overview.primary_action, crate::product::UserAction::Restart);
    assert!(rt.find("product-primary-restart").is_some());
    let home_tree = format!("{:?}", rt.elements());
    assert!(home_tree.contains("已停止"));
    for forbidden in ["sing-box", "doctor", "lease", "LaunchDaemon", "sudo"] {
        assert!(!home_tree.contains(forbidden), "home leaked {forbidden}");
    }
}

#[test]
fn main_pages_hide_engineering_terms_and_keep_them_in_advanced() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    state.route = NavRoute::Home;
    state.runtime_ready = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    for (route, key) in [
        (NavRoute::Home, "page-home"),
        (NavRoute::Traffic, "page-traffic"),
        (NavRoute::Rules, "page-rules"),
        (NavRoute::Setup, "page-settings"),
    ] {
        rt.click(route.nav_key());
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.find(key).is_some(), "route {route:?} missing {key}");
        let tree = format!("{:?}", rt.elements());
        for forbidden in [
            "sing-box",
            "PROXYBOT_",
            "LaunchDaemon",
            "sudo",
            "TUN/pf",
            "doctor",
            "lease",
            "flow counters",
            "Traffic ·",
            "Gateway ·",
            "Setup ·",
        ] {
            assert!(
                !tree.contains(forbidden),
                "route {route:?} main page leaked {forbidden:?}"
            );
        }
    }
    // Engineering details stay reachable in advanced diagnostics.
    rt.click("nav-advanced");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    let advanced = format!("{:?}", rt.elements());
    assert!(rt.find("page-rules").is_none());
    assert!(advanced.contains("doctor") || advanced.contains("诊断"));
}

#[test]
fn rules_page_only_shows_real_toggles_and_persists_content_mode() {
    let profile = TempProfile::new("rules-ui");
    let mut config = profile.config(64);
    config.initial_route = NavRoute::Rules;
    let mut state = AppState::with_backend(config, MockEngineBackend::new(0));
    // Simulate the transparent gateway transport: block QUIC is toggleable there.
    state.product_mode = crate::product::AccessMode::LanGateway;
    state.product_goal = Some(crate::product::UserGoal::WholeDevice);
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("page-rules").is_some());
    let views = rt.state.rule_preset_views();
    let block = views.iter().find(|view| view.id == "block_quic").unwrap();
    assert!(block.supported && block.toggleable);
    assert!(block.scope.contains("局域网透明网关"));
    assert!(block.limits.contains("不能保证"));
    // content_mode is a real backend toggle in every transport.
    let content = views.iter().find(|view| view.id == "content_mode").unwrap();
    assert!(content.supported && content.toggleable);
    // App/domain rule is honestly label-only: no fake passthrough toggle.
    let app = views
        .iter()
        .find(|view| view.id == "app_classification")
        .unwrap();
    assert!(app.supported && !app.toggleable);
    assert!(app.name.contains("仅标记"));
    let device = views.iter().find(|view| view.id == "device_scope").unwrap();
    assert!(device.supported && !device.toggleable);

    assert!(rt.state.toggle_rule_preset("content_mode"));
    let reloaded =
        crate::rules_presets::RulesPresets::load(&profile.dir).expect("presets persisted");
    assert_eq!(
        reloaded.content_mode,
        crate::rules_presets::ContentMode::MetadataOnly
    );
    assert!(rt.state.toggle_rule_preset("block_quic"));
    let reloaded = crate::rules_presets::RulesPresets::load(&profile.dir).unwrap();
    assert!(reloaded.block_quic);
    // Unsupported toggle is rejected honestly, never reported as success.
    assert!(!rt.state.toggle_rule_preset("app_classification"));
}

fn connection_test_row(id: u64, host: &str, path: &str) -> TrafficRow {
    TrafficRow {
        id,
        ts_ms: 1,
        time_label: "00:00:00".into(),
        method: "GET".into(),
        status: Some(404),
        host: host.into(),
        path: path.into(),
        source: "proxy".into(),
        protocol: "http".into(),
        duration_ms: Some(1),
        error: None,
        app: String::new(),
        client_ip: "192.0.2.10".into(),
        identity_source: "unknown".into(),
        confidence: "unknown".into(),
    }
}

fn connection_test_response(request_id: u64, rows: Vec<TrafficRow>) -> BridgeEvent {
    BridgeEvent::TrafficQuery(Box::new(TrafficQueryResponse {
        request_id,
        generation: 1,
        kind: TrafficQueryKind::ManualRefresh,
        filter: TrafficFilter::default(),
        data: Some(TrafficQueryData {
            total: rows.len() as u64,
            rows,
            next_cursor: None,
            total_exact: true,
            scan_limited: false,
        }),
        error: None,
    }))
}

#[test]
fn connection_test_requires_exact_host_and_nonce_path_not_any_new_traffic() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    let now = Instant::now();
    let target = ConnectionTestTarget {
        host: "example.com".into(),
        path: "/proxybot-test-unit-nonce".into(),
        url: "http://example.com/proxybot-test-unit-nonce".into(),
    };
    state.install_connection_test_for_test(target.clone(), now, 41);

    // Unrelated background traffic must not satisfy the test.
    state.apply_bridge_event(connection_test_response(
        41,
        vec![connection_test_row(1, "example.com", "/another-request")],
    ));
    assert!(matches!(state.product_test, TestState::Running { .. }));
    assert_eq!(
        state.connection_test_target(),
        Some("http://example.com/proxybot-test-unit-nonce")
    );

    // Retry with the exact expected request. Host matching is case-insensitive,
    // while the nonce path remains exact.
    state.install_connection_test_for_test(target.clone(), now, 42);
    state.apply_bridge_event(connection_test_response(
        42,
        vec![connection_test_row(2, "EXAMPLE.COM.", &target.path)],
    ));
    assert_eq!(
        state.product_test,
        TestState::Passed {
            observed_requests: 1
        }
    );
    assert!(state.connection_test_target().is_none());
}

#[test]
fn connection_test_times_out_without_the_expected_request() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    let now = Instant::now();
    state.install_connection_test_for_test(
        ConnectionTestTarget {
            host: "example.com".into(),
            path: "/proxybot-test-timeout".into(),
            url: "http://example.com/proxybot-test-timeout".into(),
        },
        now,
        7,
    );
    state.advance_connection_test_at(now + Duration::from_secs(15));
    assert_eq!(
        state.product_test,
        TestState::Failed {
            reason: "等待 15 秒后仍未观察到测试地址"
        }
    );
    assert!(state.connection_test_target().is_none());
}

#[test]
fn rules_device_scope_picker_persists_selection_and_real_gateway_devices_file() {
    let profile = TempProfile::new("rules-device-scope");
    let mut state = AppState::with_backend(profile.config(64), MockEngineBackend::new(0));
    state.product_mode = crate::product::AccessMode::LanGateway;
    let record = DeviceRecord {
        device_id: "singbox:tun:lan:phone-1".into(),
        transport: DeviceTransport::SingBox,
        identity_source: "dhcp".into(),
        confidence: "confirmed".into(),
        public_key: None,
        tunnel_addr: None,
        source_ip: Some("192.168.3.77".parse().unwrap()),
        display_name: "Test phone".into(),
        notes: String::new(),
        status: DeviceStatus::Active,
        network: Some("lan".into()),
        generation: Some(1),
        instance_id: Some("inst".into()),
        first_seen_at_ms: 1,
        last_seen_at_ms: 2,
        last_session_at_ms: Some(2),
        session_count: 1,
        revoked_at_ms: None,
        created_at_ms: 1,
        updated_at_ms: 2,
    };
    state.d5_devices.apply_updated(&record);
    let options = state.device_scope_options();
    assert_eq!(options.len(), 1);
    assert_eq!(options[0].label, "Test phone");
    assert_eq!(options[0].source_ip, "192.168.3.77");
    assert!(!options[0].selected);

    assert!(state.toggle_gateway_device_scope(&record.device_id));
    let saved = crate::rules_presets::RulesPresets::load(&profile.dir).unwrap();
    assert_eq!(
        saved.device_scope,
        crate::rules_presets::DeviceScope::Selected {
            device_ids: vec![record.device_id.clone()]
        }
    );
    let devices_file = crate::rules_presets::gateway_devices_path(&profile.dir);
    let rendered = std::fs::read_to_string(&devices_file).unwrap();
    assert!(rendered.contains("192.168.3.77/32"));
    assert!(rendered.contains("\"device_key\":\"d1\""));

    assert!(state.select_all_gateway_devices());
    let saved = crate::rules_presets::RulesPresets::load(&profile.dir).unwrap();
    assert_eq!(saved.device_scope, crate::rules_presets::DeviceScope::All);
    assert!(
        !devices_file.exists(),
        "All must remove the stale devices file"
    );
}

fn tree_contains(tree: &str, needle: &str) -> bool {
    tree.contains(needle)
}

#[test]
fn home_goal_cards_wrap_without_horizontal_overflow_at_regular_and_narrow_widths() {
    let profile = TempProfile::new("goal-overflow");
    let mut rt = real_headless(&profile, 64);
    wait_for_snapshot(&mut rt, Duration::from_secs(3));
    rt.click("nav-home");
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("home-goal-card").is_some());
    for viewport in [(920.0_f32, 720.0_f32), (620.0, 720.0)] {
        rt.set_viewport(viewport, 1.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        let warnings = rt.overflow_warnings();
        let goal_warnings: Vec<_> = warnings
            .iter()
            .filter(|w| w.path.contains("home-goal-card") || w.message.contains("home-goal-card"))
            .collect();
        assert!(
            goal_warnings.is_empty(),
            "viewport {viewport:?} home goal cards must not overflow: {goal_warnings:?}"
        );
        // Geometry: every goal button and its text child stay inside the card.
        let elements = rt.elements();
        let card = elements
            .iter()
            .find(|e| e.key.as_deref() == Some("home-goal-card"))
            .expect("home-goal-card")
            .rect;
        for goal in ["goal-debug-web", "goal-whole-device", "goal-cross-network"] {
            let button = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(goal))
                .unwrap_or_else(|| panic!("missing {goal}"))
                .clone();
            let r = button.rect;
            assert!(
                r[0] >= card[0] - 0.5 && r[0] + r[2] <= card[0] + card[2] + 0.5 && r[2] > 0.0,
                "viewport {viewport:?} {goal} button escapes its card: {r:?} vs card {card:?}"
            );
            let child_prefix = format!("{}/", button.path);
            for element in elements
                .iter()
                .filter(|e| e.path.starts_with(&child_prefix))
            {
                let c = element.rect;
                if c[2] <= 0.0 || c[3] <= 0.0 {
                    continue;
                }
                assert!(
                    c[0] >= r[0] - 0.5 && c[0] + c[2] <= r[0] + r[2] + 0.5,
                    "viewport {viewport:?} {} overflows {goal}: {c:?} vs {r:?}",
                    element.path
                );
            }
        }
    }
}

#[test]
fn confirm_dialog_autofocus_traps_focus_and_enter_activates_buttons() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    state.route = NavRoute::Traffic;
    let mut rt = RuneUi::headless_with_state(state);
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        state.connection == ConnectionState::Connected
    });
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("danger-clear-button").is_some());

    let open_dialog = |rt: &mut Runtime<AppState>| {
        rt.click("danger-clear-button");
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(rt.find("confirm-modal").is_some());
    };

    open_dialog(&mut rt);
    assert_eq!(
        rt.presented_focus_key().as_deref(),
        Some("confirm-cancel"),
        "modal initial focus must land on the safe Cancel button"
    );
    // Tab and Shift+Tab cycle only within the dialog (never background controls).
    for expected in ["confirm-confirm", "confirm-cancel"] {
        rt.key(KeyEvent::from(Key::Tab));
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.presented_focus_key().as_deref(), Some(expected));
    }
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.presented_focus_key().as_deref(), Some("confirm-confirm"));
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.presented_focus_key().as_deref(), Some("confirm-cancel"));
    // Escape cancels like before and focus returns to the trigger.
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_none());
    assert!(rt.state.dialog.is_none());
    assert_eq!(
        rt.presented_focus_key().as_deref(),
        Some("danger-clear-button"),
        "closing the modal must restore focus to its trigger"
    );

    // Reopen: Enter on the autofocused Cancel button cancels.
    open_dialog(&mut rt);
    assert_eq!(rt.presented_focus_key().as_deref(), Some("confirm-cancel"));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_none());
    assert!(rt.state.dialog.is_none());

    // Reopen: Tab to Confirm, Enter confirms and clears through the real command path.
    open_dialog(&mut rt);
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.presented_focus_key().as_deref(), Some("confirm-confirm"));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_none());
    wait_until(&mut rt, Duration::from_secs(3), |state| {
        matches!(
            state.operation,
            OperationState::Completed {
                kind: OperationKind::ClearTraffic,
                ..
            }
        )
    });

    // Space activation must stay intact too.
    open_dialog(&mut rt);
    rt.key(KeyEvent::from(Key::Tab));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.presented_focus_key().as_deref(), Some("confirm-confirm"));
    rt.key(KeyEvent::from(Key::Text(" ".into())));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("confirm-modal").is_none());
    assert!(rt.state.dialog.is_none());
}

#[test]
fn wizard_buttons_activate_on_enter_and_space_while_escape_still_closes() {
    let mut state = AppState::with_backend(mock_config(), MockEngineBackend::new(0));
    state.route = NavRoute::Home;
    state.d5_setup.apply_setup(&proxybot_core::SetupInfo {
        platform: "macos".into(),
        data_dir: "/tmp".into(),
        passthrough_path: String::new(),
        gateway_supported: true,
        lan_ip: "192.168.3.207".into(),
        quic_policy: "block".into(),
        proxy_port: 18088,
        transparent_port: 18089,
        web_port: 18899,
        ca_port: 18090,
        ca_url: "http://192.168.3.207:18090/ca.crt".into(),
        ca_page_url: "http://192.168.3.207:18090/".into(),
        gateway_active: false,
    });
    state.product_goal = Some(crate::product::UserGoal::DebugWebRequests);
    state.product_mode = crate::product::AccessMode::HttpProxy;
    state.wizard = Some(crate::wizard::WizardState::new(
        crate::product::UserGoal::DebugWebRequests,
        crate::product::AccessMode::HttpProxy,
    ));
    state.wizard_open = true;
    let mut rt = RuneUi::headless_with_state(state);
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("wizard-modal").is_some());
    assert!(
        rt.find("wizard-primary").is_some(),
        "step 1 must be ready with a live CA page in this fixture"
    );

    let focus_key = |rt: &mut Runtime<AppState>, key: &str| -> bool {
        for _ in 0..24 {
            if rt.presented_focus_key().as_deref() == Some(key) {
                return true;
            }
            rt.key(KeyEvent::from(Key::Tab));
            rt.frame(1.0 / 60.0);
        }
        rt.presented_focus_key().as_deref() == Some(key)
    };

    // Enter on the focused wizard-primary advances exactly like Space/click.
    assert!(focus_key(&mut rt, "wizard-primary"));
    assert_eq!(rt.state.wizard.as_ref().map(|w| w.step), Some(0));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(
        rt.state.wizard.as_ref().map(|w| w.step),
        Some(1),
        "Enter on wizard-primary must advance the wizard"
    );
    assert!(rt.find("wizard-modal").is_some());
    assert!(rt.state.wizard_open);

    // Space keeps working on the same control (step 2 -> step 3).
    assert!(focus_key(&mut rt, "wizard-primary"));
    rt.key(KeyEvent::from(Key::Text(" ".into())));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.wizard.as_ref().map(|w| w.step), Some(2));
    assert!(rt.state.wizard_open);

    // Escape still closes the wizard.
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
    assert!(rt.find("wizard-modal").is_none());

    // Reopen and close through Enter on the focused wizard-close-button.
    assert!(rt.state.open_wizard());
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("wizard-modal").is_some());
    assert!(focus_key(&mut rt, "wizard-close-button"));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.wizard_open);
    assert!(rt.find("wizard-modal").is_none());
}
