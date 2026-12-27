//! Headless regression, typed bridge and redaction tests for the D3 shell.

use crate::app::{AppConfig, AppState, OperationState, Phase, SnapshotState};
use crate::bridge::{
    AppSnapshot, BridgeBackend, BridgeCommand, BridgeConfig, BridgeSubmitError, ConnectionState,
    EngineBridge, MockEngineBackend, OperationKind,
};
use crate::lifecycle;
use crate::navigation::NavRoute;
use crate::rune_ui::RuneUi;
use rune::{ClipboardContent, Env, Ime, Key, KeyEvent, QuitReason, Runtime, TextEdit};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn headless_config() -> AppConfig {
    AppConfig {
        bridge: BridgeConfig::default()
            .with_heartbeat_ms(0)
            .with_refresh_delay_ms(250)
            .with_reconnect_delay_ms(20)
            .with_traffic_rows(64),
        auto_exit_ms: None,
        status_file: None,
        initial_route: NavRoute::Traffic,
    }
}

fn headless() -> Runtime<AppState> {
    RuneUi::headless_with_state(AppState::new(headless_config(), MockEngineBackend::new(64)))
}

fn wait_for_snapshot(rt: &mut Runtime<AppState>, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        rt.frame(1.0 / 60.0);
        if matches!(rt.state.snapshot, SnapshotState::Ready(_)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "snapshot not ready; connection={:?}",
            rt.state.connection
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
            "condition not reached; operation={} connection={} last={}",
            rt.state.operation.label(),
            rt.state.connection.label(),
            rt.state.last_event
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn temp_status_path(label: &str) -> std::path::PathBuf {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "proxybot-desktop-{label}-{}-{}.json",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

#[test]
fn headless_shell_renders_navigation_theme_and_chinese_draft() {
    let mut rt = headless();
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
    let mut rt = headless();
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
    assert!(
        matches!(&rt.state.snapshot, SnapshotState::Ready(snapshot) if snapshot.traffic.is_empty())
    );
    rt.frame(1.0 / 60.0);
    assert!(rt.find("traffic-empty").is_some());
}

#[test]
fn headless_ime_commit_focus_copy_and_paste_work() {
    let mut rt = headless();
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
    let mut rt = RuneUi::headless_with_state(AppState::new(
        AppConfig {
            bridge: BridgeConfig::default()
                .with_heartbeat_ms(0)
                .with_traffic_rows(10_000),
            auto_exit_ms: None,
            status_file: None,
            initial_route: NavRoute::Traffic,
        },
        MockEngineBackend::new(10_000),
    ));
    rt.frame(0.0);
    assert!(rt.find("row-0").is_some());
    let (_, max_y) = rt.scroll_max_f64("rows-scroll").expect("scroll max");
    assert!(max_y > 100_000.0, "virtual extent {max_y}");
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
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, String> {
        std::thread::sleep(Duration::from_millis(120));
        MockEngineBackend::new(self.rows).initial_snapshot()
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, String> {
        MockEngineBackend::new(self.rows).initial_snapshot()
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, String> {
        Ok(AppSnapshot::empty_loading_placeholder())
    }
}

struct InitialErrorBackend;

impl BridgeBackend for InitialErrorBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, String> {
        Err("startup token=INITIAL-TOKEN-SECRET body=INITIAL-BODY-SECRET".into())
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, String> {
        Err("token=REFRESH-TOKEN-SECRET".into())
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, String> {
        Err("token=CLEAR-TOKEN-SECRET".into())
    }
}

#[test]
fn loading_and_error_states_are_typed_visible_and_redacted() {
    let mut slow =
        RuneUi::headless_with_state(AppState::new(headless_config(), SlowBackend { rows: 8 }));
    slow.frame(0.0);
    assert!(matches!(slow.state.snapshot, SnapshotState::Loading));
    assert!(slow.find("traffic-loading").is_some());
    assert!(slow.find("row-0").is_some());
    wait_for_snapshot(&mut slow, Duration::from_secs(3));
    slow.frame(1.0 / 60.0);
    assert!(slow.find("traffic-ready").is_some());

    let mut error =
        RuneUi::headless_with_state(AppState::new(headless_config(), InitialErrorBackend));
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
    let mut rt = headless();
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
    let mut rt = headless();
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
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, String> {
        Ok(AppSnapshot::empty_loading_placeholder())
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, String> {
        Err(concat!(
            "Authorization: Bearer TOPSECRET-TOKEN\n",
            "body=BODY-SECRET\n",
            "-----BEGIN PRIVATE KEY-----\n",
            "KEY-SECRET\n",
            "-----END PRIVATE KEY-----"
        )
        .into())
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, String> {
        Err(concat!(
            "[Peer]\n",
            "PrivateKey = PEER-SECRET\n",
            "PresharedKey = PSK-SECRET\n",
            "Endpoint = peer.invalid:51820\n",
            "token=CLEAR-SECRET"
        )
        .into())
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
    let mut config = headless_config();
    config.status_file = Some(status_path.clone());
    let mut state = AppState::new(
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
    let mut rt = headless();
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
    let mut rt = RuneUi::headless_with_state(AppState::new(headless_config(), backend));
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
    let mut rt = headless();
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

#[allow(dead_code)]
fn _env_anchor(_: Env) {}
