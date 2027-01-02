//! Window/app lifecycle: setup, poll, typed quit/close cleanup and auto-exit wake.

use crate::RUNE_REV;
use crate::app::{AppState, PageRevealStep, Phase, ToastKind};
use crate::diagnostics::DiagLevel;
use crate::navigation::NavRoute;
use crate::redaction::RedactedText;
use rune::{Key, KeyEvent, Tx, Waker};

static PROCESS_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub fn mark_process_start() {
    let _ = PROCESS_START.set(std::time::Instant::now());
}

pub fn elapsed_ms() -> u64 {
    PROCESS_START
        .get()
        .map(|start| start.elapsed().as_millis() as u64)
        .unwrap_or(0)
}

/// Startup: record timeline, start the Tokio bridge with the UI waker, schedule the detached
/// auto-exit waker (which only wakes the UI; it never exits from a background thread/task).
pub fn setup(state: &mut AppState, waker: Waker) {
    state.lifecycle.setup_ms = elapsed_ms();
    state.lifecycle.phase = Phase::Running;
    // Real app bundles install the macOS NSWorkspace/SystemConfiguration
    // recovery observers here (main thread). Tests inject a fake source;
    // `cargo test` builds never touch real system notification centers.
    #[cfg(not(test))]
    if state.in_app_bundle() {
        state.install_platform_recovery_events();
    }
    if let Err(error) = state.start_bridge(Some(waker.clone())) {
        let message = RedactedText::new(format!("bridge start failed: {error}"));
        state.last_error = Some(message.clone());
        state.last_event = message.clone();
        state.lifecycle.phase = Phase::Failed;
        state.diagnostics.push(DiagLevel::Error, message.as_str());
        state.add_toast(ToastKind::Error, message.as_str());
    }
    if let Some(ms) = state.config.auto_exit_ms {
        // Detached timer only wakes the UI; it never exits from a background thread/task.
        let timer_waker = waker;
        let _ = std::thread::Builder::new()
            .name("pb2-auto-exit".into())
            .spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                timer_waker();
            });
    }
    state.write_status_now(RUNE_REV);
}

/// UI-thread poll: first-poll timing, auto-exit request through `tx.quit()`, bounded bridge-event
/// drain and status writes. No database/TLS/socket/large-file work runs here.
pub fn poll(state: &mut AppState, _dt: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if state.lifecycle.first_poll_ms == 0 {
        state.lifecycle.first_poll_ms = elapsed_ms();
        changed = true;
    }
    if let Some(ms) = state.config.auto_exit_ms
        && !state.lifecycle.exit_requested
        && state.lifecycle.started_at.elapsed() >= std::time::Duration::from_millis(ms)
    {
        state.lifecycle.exit_requested = true;
        state.lifecycle.phase = Phase::Closing;
        let text = RedactedText::from_trusted_safe(format!("auto-exit requested after {ms}ms"));
        state.last_event = text.clone();
        state.diagnostics.push(DiagLevel::Info, text.as_str());
        state.write_status_now(RUNE_REV);
        tx.quit();
        return true;
    }
    if state.lifecycle.exit_requested || state.is_closing() {
        return changed;
    }
    if state.has_recovery_event_source() {
        if state.poll_host_recovery_events() {
            changed = true;
        }
        // Observer threads publish raw events and the coordinator debounces
        // them on the UI thread; keep polling at a bounded cadence so wake /
        // network / helper transitions are consumed without waiting for an
        // unrelated bridge event.
        tx.wake_after(std::time::Duration::from_millis(250));
    }
    // Route-change progressive reveal: keep the input's encoded frame to the cheap
    // shell, schedule the immediate follow-up frame, then build the full page body.
    match state.advance_page_reveal() {
        PageRevealStep::ShellFrame | PageRevealStep::PartialFrame => {
            changed = true;
            tx.wake_after(std::time::Duration::ZERO);
        }
        PageRevealStep::FullFrame => changed = true,
        PageRevealStep::Idle => {}
    }
    if state.connection_test_target().is_some() {
        state.advance_connection_test();
        // Poll retries and the deadline do not depend on an unrelated bridge
        // event arriving, so keep the UI awake at a bounded cadence.
        tx.wake_after(std::time::Duration::from_millis(250));
        changed = true;
    }
    let batch = state.config.bridge.poll_batch.max(1);
    if state.apply_bridge_events(batch) {
        changed = true;
    }
    if changed {
        state.write_status_now(RUNE_REV);
        tx.instant();
    }
    changed
}

/// AppSpec root key handler: Escape dismisses confirm dialog/wizard; Cmd/Ctrl+1..5 switches
/// primary route (首页/设备/网络活动/规则/设置), Cmd/Ctrl+6 opens advanced diagnostics.
pub fn on_key(state: &mut AppState, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        if state.dialog.is_some() {
            state.cancel_dialog();
            return true;
        }
        if state.guide_open || state.wizard_open {
            if state.wizard_open {
                state.close_wizard();
            }
            if state.guide_open {
                state.close_guide();
            }
            return true;
        }
    }
    if let Key::Command(ch) = event.key {
        let route = match ch {
            '1' => Some(NavRoute::Home),
            '2' => Some(NavRoute::Devices),
            '3' => Some(NavRoute::Traffic),
            '4' => Some(NavRoute::Rules),
            '5' => Some(NavRoute::Setup),
            '6' => Some(NavRoute::Gateway),
            _ => None,
        };
        if let Some(route) = route {
            if state.wizard_open {
                state.close_wizard();
            }
            if state.guide_open {
                state.close_guide();
            }
            state.navigate_to(route);
            return true;
        }
    }
    false
}

/// Idempotent cleanup shared by App::on_quit, App::on_close and explicit test calls. The bridge
/// task is cancelled and joined before status is marked stopped; repeated quit/close hooks cannot
/// run cleanup twice.
pub fn force_cleanup(state: &mut AppState) -> bool {
    if state.lifecycle.quit_cleanup_count > 0 {
        return false;
    }
    state.lifecycle.quit_cleanup_count = 1;
    state.lifecycle.phase = Phase::Closing;
    state.lifecycle.exit_requested = true;
    state.connection = crate::bridge::ConnectionState::Closing;
    state.clear_d5_sensitive();
    if let Some(kind) = state.operation.pending_kind() {
        state.operation = crate::app::OperationState::Cancelled { kind };
    }
    state.write_status_now(RUNE_REV);
    let report = state.shutdown_bridge();
    match report {
        Some(report) => {
            state.lifecycle.bridge_joined = report.joined;
            state.lifecycle.bridge_closed = report.bridge_closed;
            state.connection = report.state;
        }
        None => {
            state.lifecycle.bridge_joined = false;
            state.lifecycle.bridge_closed = false;
            state.connection = crate::bridge::ConnectionState::Closed;
        }
    }
    state.lifecycle.phase = Phase::Stopped;
    state.last_event = RedactedText::from_trusted_safe("quit cleanup complete");
    state
        .diagnostics
        .push(DiagLevel::Info, "quit cleanup complete");
    state.write_status_now(RUNE_REV);
    true
}

/// Rune `App::on_quit` / `App::on_close` hook: explicit cancellation + join through the UI path.
pub fn quit_cleanup(state: &mut AppState, _tx: &mut Tx) {
    let _ = force_cleanup(state);
}
