//! Headless regression, typed bridge, real-engine integration and redaction tests
//! for the D3 shell. Production `AppState::new` uses the real `EngineBackend`;
//! `cfg(test)` mock/custom backends exist only for deterministic injection tests.

use crate::app::{AppConfig, AppState, OperationState, Phase, SnapshotState};
use crate::bridge::{
    AppSnapshot, BackendErrorKind, BridgeBackend, BridgeBackendError, BridgeCommand, BridgeConfig,
    BridgeSubmitError, ConnectionState, EngineBridge, MockEngineBackend, OperationKind,
};
use crate::lifecycle;
use crate::navigation::NavRoute;
use crate::rune_ui::RuneUi;
use proxybot_engine::store::Captured;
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
        "theme-toggle",
        "copy-diagnostics-button",
        "nav-traffic",
        "nav-devices",
        "nav-gateway",
        "nav-setup",
        "draft-input",
        "copy-button",
        "paste-button",
        "rows-scroll",
        "row-0",
        "bridge-status",
        "refresh-button",
        "cancel-button",
        "disconnect-button",
        "reconnect-button",
    ] {
        assert!(rt.find(key).is_some(), "missing keyed element {key}");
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
        NavRoute::Gateway,
        NavRoute::Setup,
        NavRoute::Traffic,
    ] {
        rt.click(route.nav_key());
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.route, route);
    }
    assert!(rt.state.navigate_count >= 4);

    // Cmd/Ctrl+number keyboard navigation shortcut.
    rt.key(KeyEvent::from(Key::Command('2')));
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.route, NavRoute::Devices);
    rt.click("nav-setup");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("diagnostics-card").is_some());
    rt.click("nav-traffic");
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
    assert_eq!(rt.state.traffic.rows.len(), 1, "real SQLite row in traffic state");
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

#[allow(dead_code)]
fn _env_anchor(_: Env) {}
