//! Minimal, disposable ProxyBot native desktop spike using a pinned Rune source.
//!
//! This crate is intentionally isolated from `minimal/`: it is a feasibility probe,
//! not production code.

use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rune::tok::type_;
use rune::{
    App, AppSpec, Cx, El, GrowthSpec, ScrollSpec, TextEdit, TextStyle, Tx, Waker, col, el, row,
    text, text_input, tok,
};
use tokio::sync::mpsc::{self, Receiver, error::TryRecvError, error::TrySendError};

pub const RUNE_REV: &str = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75";
pub const BRIDGE_CAPACITY: usize = 8;
pub const VIRTUAL_ROW_COUNT: usize = 10_000;
pub const BRIDGE_POLL_BATCH: usize = 4;
/// Default heartbeat interval. Set `PB2_SPIKE_HEARTBEAT_MS=0` for a genuinely idle
/// window (the bridge task still waits cancellably on its shutdown channel).
pub const DEFAULT_HEARTBEAT_MS: u64 = 250;

static PROCESS_START: OnceLock<Instant> = OnceLock::new();

fn elapsed_ms() -> u64 {
    PROCESS_START
        .get()
        .map(|start| start.elapsed().as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Heartbeat { seq: u64 },
}

#[derive(Default)]
pub struct BridgeStats {
    pub produced: AtomicU64,
    pub dropped_full: AtomicU64,
    pub received: AtomicU64,
    pub tasks_started: AtomicU64,
    pub tasks_stopped: AtomicBool,
}

struct EventBridge {
    runtime: Option<tokio::runtime::Runtime>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

impl EventBridge {
    /// Explicitly signal cancellation, wait for the Tokio task to finish (bounded at 2 s),
    /// and drop the runtime. Returns true only when the task joined cleanly.
    fn shutdown(&mut self) -> bool {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        let Some(runtime) = self.runtime.take() else {
            return false;
        };
        let Some(mut join) = self.join.take() else {
            drop(runtime);
            return false;
        };
        let joined = runtime.block_on(async {
            match tokio::time::timeout(Duration::from_secs(2), &mut join).await {
                Ok(Ok(())) => true,
                Ok(Err(_)) => false,
                Err(_) => {
                    join.abort();
                    let _ = tokio::time::timeout(Duration::from_millis(200), &mut join).await;
                    false
                }
            }
        });
        drop(runtime);
        joined
    }
}

impl Drop for EventBridge {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

pub struct State {
    pub dark: bool,
    pub draft: TextEdit,
    pub status_line: String,
    pub last_event: String,
    pub event_count: u64,
    pub bridge_closed: bool,
    pub bridge_joined: bool,
    pub phase: &'static str,
    pub quit_cleanup_count: u32,
    pub setup_ms: u64,
    pub first_poll_ms: u64,
    pub stats: Arc<BridgeStats>,
    rx: Option<Receiver<BridgeEvent>>,
    bridge: Option<EventBridge>,
    started_at: Instant,
    auto_exit_ms: Option<u64>,
    exit_requested: bool,
    heartbeat_ms: u64,
}

impl Default for State {
    fn default() -> Self {
        let auto_exit_ms = std::env::var("PB2_SPIKE_EXIT_AFTER_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok());
        let heartbeat_ms = std::env::var("PB2_SPIKE_HEARTBEAT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(DEFAULT_HEARTBEAT_MS);
        Self {
            dark: false,
            draft: TextEdit::new("你好，ProxyBot！\n第一行中文输入测试"),
            status_line: "bridge: not started".into(),
            last_event: "none".into(),
            event_count: 0,
            bridge_closed: false,
            bridge_joined: false,
            phase: "starting",
            quit_cleanup_count: 0,
            setup_ms: 0,
            first_poll_ms: 0,
            stats: Arc::new(BridgeStats::default()),
            rx: None,
            bridge: None,
            started_at: Instant::now(),
            auto_exit_ms,
            exit_requested: false,
            heartbeat_ms,
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        // Headless tests and orderly shutdowns may drop state without running the quit hook;
        // make sure the bridge is still explicitly cancelled and joined.
        if let Some(mut bridge) = self.bridge.take() {
            let joined = bridge.shutdown();
            self.rx = None;
            self.bridge_joined = joined;
            self.bridge_closed = joined && self.stats.tasks_stopped.load(Ordering::SeqCst);
            if self.phase != "stopped" {
                self.phase = "dropped";
            }
        }
    }
}

impl State {
    fn start_bridge(&mut self, waker: Waker) -> Result<(), String> {
        if self.bridge.is_some() {
            return Ok(());
        }
        let (tx, rx) = mpsc::channel::<BridgeEvent>(BRIDGE_CAPACITY);
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let stats = Arc::clone(&self.stats);
        let stats_task = Arc::clone(&stats);
        let heartbeat_ms = self.heartbeat_ms;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .thread_name("pb2-tokio-bridge")
            .build()
            .map_err(|e| format!("tokio runtime build failed: {e}"))?;
        let join = runtime.spawn(async move {
            stats_task.tasks_started.fetch_add(1, Ordering::SeqCst);
            let period = if heartbeat_ms == 0 {
                // Idle mode: no periodic events and no status redraws; the task remains
                // alive on a long timer and is still woken immediately by cancellation.
                Duration::from_secs(86_400)
            } else {
                Duration::from_millis(heartbeat_ms)
            };
            let mut ticker = tokio::time::interval(period);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticker.tick().await; // consume Tokio's immediate first tick
            let mut seq = 0u64;
            loop {
                tokio::select! {
                    _ = &mut cancel_rx => break,
                    _ = ticker.tick() => {
                        seq += 1;
                        stats_task.produced.fetch_add(1, Ordering::SeqCst);
                        match tx.try_send(BridgeEvent::Heartbeat { seq }) {
                            Ok(()) => { waker(); }
                            Err(TrySendError::Full(_)) => {
                                stats_task.dropped_full.fetch_add(1, Ordering::SeqCst);
                                waker();
                            }
                            Err(TrySendError::Closed(_)) => break,
                        }
                    }
                }
            }
            stats_task.tasks_stopped.store(true, Ordering::SeqCst);
        });
        self.stats = stats;
        self.rx = Some(rx);
        self.bridge = Some(EventBridge {
            runtime: Some(runtime),
            cancel: Some(cancel_tx),
            join: Some(join),
        });
        Ok(())
    }

    pub fn bridge_running(&self) -> bool {
        self.bridge.is_some() && !self.bridge_closed
    }

    pub fn draft_text(&self) -> &str {
        &self.draft.text
    }

    pub fn refresh_status(&mut self) {
        let s = &self.stats;
        self.status_line = format!(
            "tokio bridge: events={} dropped_full={} received={} bridge_closed={} | rows={} virtualized",
            s.produced.load(Ordering::SeqCst),
            s.dropped_full.load(Ordering::SeqCst),
            s.received.load(Ordering::SeqCst),
            self.bridge_closed,
            VIRTUAL_ROW_COUNT
        );
    }

    fn write_status_file(&self) {
        let Some(path) = std::env::var_os("PB2_SPIKE_STATUS_FILE") else {
            return;
        };
        let s = &self.stats;
        let auto_exit = self
            .auto_exit_ms
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into());
        let json = format!(
            "{{\"rune_rev\":\"{RUNE_REV}\",\"phase\":\"{}\",\"dark\":{},\"draft_bytes\":{},\"draft_text\":\"{}\",\"event_count\":{},\"last_event\":\"{}\",\"bridge_closed\":{},\"bridge_running\":{},\"bridge_joined\":{},\"quit_cleanup_count\":{},\"produced\":{},\"dropped_full\":{},\"received\":{},\"tasks_started\":{},\"tasks_stopped\":{},\"setup_ms\":{},\"first_poll_ms\":{},\"heartbeat_ms\":{},\"auto_exit_ms\":{},\"uptime_ms\":{},\"rune_cpu_first\":\"{}\",\"rune_gpu_backend\":\"{}\"}}\n",
            self.phase,
            self.dark,
            self.draft.text.len(),
            escape_json(&self.draft.text),
            self.event_count,
            escape_json(&self.last_event),
            self.bridge_closed,
            self.bridge_running(),
            self.bridge_joined,
            self.quit_cleanup_count,
            s.produced.load(Ordering::SeqCst),
            s.dropped_full.load(Ordering::SeqCst),
            s.received.load(Ordering::SeqCst),
            s.tasks_started.load(Ordering::SeqCst),
            s.tasks_stopped.load(Ordering::SeqCst),
            self.setup_ms,
            self.first_poll_ms,
            self.heartbeat_ms,
            auto_exit,
            self.started_at.elapsed().as_millis(),
            escape_json(&std::env::var("RUNE_CPU_FIRST").unwrap_or_default()),
            escape_json(&std::env::var("RUNE_GPU_BACKEND").unwrap_or_default()),
        );
        let path = std::path::PathBuf::from(path);
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn setup(state: &mut State, waker: Waker) {
    state.setup_ms = elapsed_ms();
    state.phase = "running";
    let timer_waker = waker.clone();
    if let Err(err) = state.start_bridge(waker) {
        state.last_event = format!("bridge start error: {err}");
    }
    // Auto-exit timer: a detached std::thread only wakes the UI at the deadline; it does
    // not emit frames before then, so an idle window stays genuinely idle. The poll pass
    // calls tx.quit(), which runs the same App::on_quit cleanup hook as the Quit button.
    if let Some(ms) = state.auto_exit_ms {
        let _ = std::thread::Builder::new()
            .name("pb2-auto-exit".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                timer_waker();
            });
    }
    state.refresh_status();
    state.write_status_file();
}

fn poll(state: &mut State, _dt: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if state.first_poll_ms == 0 {
        state.first_poll_ms = elapsed_ms();
        changed = true;
    }
    if let Some(ms) = state.auto_exit_ms
        && !state.exit_requested
        && state.started_at.elapsed() >= Duration::from_millis(ms)
    {
        state.exit_requested = true;
        state.phase = "quitting";
        state.last_event = format!("auto-exit requested after {ms}ms");
        state.refresh_status();
        state.write_status_file();
        tx.quit();
        return true;
    }
    if state.exit_requested {
        return false;
    }
    let mut events = Vec::new();
    if let Some(rx) = state.rx.as_mut() {
        for _ in 0..BRIDGE_POLL_BATCH {
            match rx.try_recv() {
                Ok(ev) => events.push(ev),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !state.bridge_closed {
                        state.bridge_closed = true;
                        changed = true;
                    }
                    break;
                }
            }
        }
    }
    for ev in events {
        state.stats.received.fetch_add(1, Ordering::SeqCst);
        match ev {
            BridgeEvent::Heartbeat { seq } => {
                state.event_count = seq;
                state.last_event = format!("tokio heartbeat #{seq}");
                changed = true;
            }
        }
    }
    if changed {
        state.refresh_status();
        state.write_status_file();
        tx.instant();
    }
    changed
}

/// Runs on the real app quit/close path (Rune's fast exit does not drop state). Explicitly
/// cancels and joins the Tokio task, then writes the final status snapshot so exit evidence
/// proves cleanup through App::on_quit, not timer self-termination.
fn quit_cleanup(state: &mut State, _tx: &mut Tx) {
    if state.quit_cleanup_count > 0 {
        return;
    }
    let joined = if let Some(mut bridge) = state.bridge.take() {
        bridge.shutdown()
    } else {
        false
    };
    state.rx = None;
    state.bridge_joined = joined;
    state.bridge_closed = joined && state.stats.tasks_stopped.load(Ordering::SeqCst);
    state.phase = "stopped";
    state.quit_cleanup_count = 1;
    state.refresh_status();
    state.write_status_file();
}

fn view(s: &State, _cx: &mut Cx<State>) -> El {
    let t = tok::theme(s.dark);
    let title = text("ProxyBot 原生客户端 Spike · Rune 可行性")
        .font(type_::TITLE)
        .color(t.text);
    let theme_label = if s.dark {
        "切换到浅色主题"
    } else {
        "切换到深色主题"
    };
    let theme_button = el()
        .key("theme-toggle")
        .role("button")
        .label(theme_label)
        .focusable(true)
        .px(12.0)
        .py(7.0)
        .radius(8.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .on_press(|s: &mut State| {
            s.dark = !s.dark;
            s.refresh_status();
            s.write_status_file();
        })
        .child(
            text(theme_label)
                .font(TextStyle::new(13.0, 500.0))
                .color(t.text),
        );

    let draft_label = text("可编辑多行输入 / 中文 IME / 复制粘贴")
        .font(TextStyle::new(13.0, 500.0))
        .color(t.text_secondary);
    let draft = text_input(&s.draft, TextStyle::new(15.0, 400.0))
        .key("draft-input")
        .label("草稿输入")
        .w_full()
        .min_h(105.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(t.card)
        .color(t.text)
        .return_inserts_newline(true)
        .on_edit(|s: &mut State| &mut s.draft);

    let draft_text = text(format!(
        "当前草稿（{} 字节）：{}",
        s.draft.text.len(),
        s.draft.text
    ))
    .key("draft-preview")
    .font(TextStyle::new(12.0, 400.0))
    .color(t.text_secondary);

    let copy_button = el()
        .key("copy-button")
        .role("button")
        .label("复制草稿")
        .focusable(true)
        .px(12.0)
        .py(7.0)
        .radius(8.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .on_press(|s: &mut State, tx: &mut Tx| {
            tx.copy(s.draft.text.clone());
            s.last_event = format!("copied {} bytes", s.draft.text.len());
            s.refresh_status();
            s.write_status_file();
        })
        .child(
            text("复制草稿")
                .font(TextStyle::new(13.0, 500.0))
                .color(t.text),
        );

    let paste_button = el()
        .key("paste-button")
        .role("button")
        .label("粘贴到草稿")
        .focusable(true)
        .px(12.0)
        .py(7.0)
        .radius(8.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .on_press(|s: &mut State, tx: &mut Tx| {
            tx.read_clipboard(|s: &mut State, content, _tx: &mut Tx| {
                s.draft.insert(content.text());
                s.last_event = format!("pasted {} bytes", content.text().len());
                s.refresh_status();
                s.write_status_file();
            });
            s.last_event = "paste requested".into();
            s.refresh_status();
            s.write_status_file();
        })
        .child(
            text("粘贴到草稿")
                .font(TextStyle::new(13.0, 500.0))
                .color(t.text),
        );

    let quit_button = el()
        .key("quit-button")
        .role("button")
        .label("退出")
        .focusable(true)
        .px(12.0)
        .py(7.0)
        .radius(8.0)
        .fill(t.card)
        .border(1.0, t.card_border)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.exit_requested = true;
            s.last_event = "quit button".into();
            s.refresh_status();
            s.write_status_file();
            tx.quit();
        })
        .child(text("退出").font(TextStyle::new(13.0, 500.0)).color(t.text));

    let status = text(format!(
        "{}\nbridge: {} | last: {} | cpu_first_env={}",
        s.status_line,
        if s.bridge_running() {
            "running"
        } else {
            "stopped/closed"
        },
        s.last_event,
        std::env::var("RUNE_CPU_FIRST").unwrap_or_else(|_| "unset".into())
    ))
    .key("bridge-status")
    .font(TextStyle::new(12.0, 400.0))
    .color(t.text_secondary);

    let rows_scroll = col()
        .key("rows-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .fill(t.card)
        .radius(8.0)
        .child(
            col()
                .key("rows")
                .w_full()
                .px(8.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    VIRTUAL_ROW_COUNT,
                    30.0,
                    |_s: &State, i| format!("row-{i}").into(),
                    move |_s: &State, i| {
                        let label = format!("{i:05} · 虚拟列表行 · 中文可读性检查 · virtual_rows");
                        row()
                            .key(format!("row-{i}"))
                            .w_full()
                            .h(30.0)
                            .items_center()
                            .px(6.0)
                            .child(text(label).font(TextStyle::new(13.0, 400.0)).color(t.text))
                    },
                ),
        );

    col()
        .w_full()
        .h_full()
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .fill(t.bg)
        .child(
            row()
                .w_full()
                .items_center()
                .justify_between()
                .child(title)
                .child(theme_button),
        )
        .child(draft_label)
        .child(draft)
        .child(draft_text)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(copy_button)
                .child(paste_button)
                .child(quit_button),
        )
        .child(status)
        .child(rows_scroll)
}

pub fn app_spec() -> AppSpec<State> {
    AppSpec {
        setup: Some(setup),
        poll: Some(poll),
        ..AppSpec::new("ProxyBot Rune Spike", (920.0, 720.0), State::default, view)
    }
}

fn build_app() -> App<State> {
    App::new(app_spec())
        .cpu_first(rune::CpuFirst::Auto)
        .on_quit(quit_cleanup)
        .on_close(quit_cleanup)
}

fn main() {
    let _ = PROCESS_START.set(Instant::now());
    if let Err(err) = build_app().try_run() {
        eprintln!("proxybot-desktop-spike: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{ClipboardContent, Env, Ime, Runtime};
    use std::time::Instant;

    fn headless() -> Runtime<State> {
        build_app().headless_runtime((920.0, 720.0), Env::new(false, 1.0))
    }

    #[test]
    fn headless_renders_chinese_and_exposes_element_tree() {
        let mut rt = headless();
        rt.frame(0.0);
        for key in [
            "theme-toggle",
            "draft-input",
            "copy-button",
            "paste-button",
            "rows-scroll",
            "row-0",
            "bridge-status",
        ] {
            assert!(rt.find(key).is_some(), "missing keyed element {key}");
        }
        assert!(
            rt.state.draft_text().contains("中文"),
            "draft contains Chinese"
        );
        assert!(
            rt.find("row-9999").is_none(),
            "far virtual row must not be mounted at top"
        );
        assert!(
            rt.elements().len() > 10,
            "expected a non-empty element tree"
        );
    }

    #[test]
    fn headless_ime_commit_and_theme_toggle() {
        let mut rt = headless();
        rt.frame(0.0);
        assert!(!rt.state.dark);
        rt.click("theme-toggle");
        assert!(rt.state.dark, "theme toggle updates state");
        rt.click("draft-input");
        rt.frame(1.0 / 60.0);
        rt.ime(Ime::Preedit("zhongwen".into(), Some((8, 8)), Vec::new()));
        rt.frame(1.0 / 60.0);
        rt.ime(Ime::Commit("中文IME提交".into()));
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.draft_text().contains("中文IME提交"),
            "IME commit reaches TextEdit: {:?}",
            rt.state.draft_text()
        );
    }

    #[test]
    fn quit_hook_explicitly_cancels_and_joins_the_bridge() {
        let mut rt = headless();
        rt.frame(0.0);
        let stats = Arc::clone(&rt.state.stats);
        assert_eq!(stats.tasks_started.load(Ordering::SeqCst), 1);
        assert!(rt.state.bridge_running());
        assert_eq!(rt.state.quit_cleanup_count, 0);

        // The button queues Shell::Quit through tx.quit(); the host delivers that shell
        // request as an accepted quit, which runs the same App::on_quit hook.
        rt.click("quit-button");
        assert_eq!(
            rt.request_quit(rune::QuitReason::User),
            rune::QuitResponse::Quit
        );

        assert_eq!(rt.state.quit_cleanup_count, 1);
        assert!(rt.state.bridge_joined);
        assert!(rt.state.bridge_closed);
        assert!(!rt.state.bridge_running());
        assert_eq!(rt.state.phase, "stopped");
        assert_eq!(stats.tasks_started.load(Ordering::SeqCst), 1);
        assert!(stats.tasks_stopped.load(Ordering::SeqCst));
    }

    #[test]
    fn headless_copy_and_paste_requests_are_bounded_and_work() {
        let mut rt = headless();
        rt.frame(0.0);
        rt.click("copy-button");
        let copy = rt
            .take_copy_request()
            .expect("copy button queues clipboard write");
        assert_eq!(copy.content().text(), rt.state.draft.text);

        rt.click("paste-button");
        let reqs = rt.take_clipboard_read_requests();
        assert_eq!(
            reqs.len(),
            1,
            "paste button queues one clipboard read request"
        );
        assert!(rt.complete_clipboard_read(reqs[0].id, ClipboardContent::new("粘贴中文内容")));
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.draft_text().contains("粘贴中文内容"),
            "paste reaches TextEdit: {:?}",
            rt.state.draft_text()
        );
    }

    #[test]
    fn headless_virtual_rows_scroll_and_window() {
        let mut rt = headless();
        rt.frame(0.0);
        assert!(rt.find("row-0").is_some());
        let (_, max_y) = rt
            .scroll_max_f64("rows-scroll")
            .expect("scroll max for rows-scroll");
        assert!(
            max_y > 100_000.0,
            "large virtual list has large scroll extent: {max_y}"
        );
        let (x, y) = rt.find("rows-scroll").expect("rows-scroll geometry");
        rt.pointer_move(x, y);
        let before = rt.scroll_offset_f64("rows-scroll").unwrap().1;
        for _ in 0..24 {
            rt.wheel(x, y, -300.0);
            rt.frame(1.0 / 60.0);
        }
        let after = rt.scroll_offset_f64("rows-scroll").unwrap().1;
        assert!(
            after > before,
            "wheel scrolls virtual list: {before} -> {after}"
        );
        assert!(
            after > 1000.0,
            "virtual list scrolled far enough to move its window: {after}"
        );
        assert!(
            rt.find("row-0").is_none(),
            "head row unmounted after scrolling away"
        );
        assert!(
            rt.find("row-9999").is_none(),
            "tail row still outside the window"
        );
    }

    #[test]
    fn tokio_bridge_events_are_delivered_and_drop_cancels_cleanly() {
        let mut rt = headless();
        rt.frame(0.0);
        let stats = Arc::clone(&rt.state.stats);
        assert!(rt.state.bridge.is_some(), "setup starts bridge");
        assert!(rt.state.bridge_running());
        let start = Instant::now();
        while stats.received.load(Ordering::SeqCst) < 2 && start.elapsed() < Duration::from_secs(3)
        {
            std::thread::sleep(Duration::from_millis(30));
            rt.frame(1.0 / 60.0);
        }
        assert!(
            stats.received.load(Ordering::SeqCst) >= 2,
            "tokio events delivered: {}",
            stats.received.load(Ordering::SeqCst)
        );
        assert!(rt.state.event_count > 0);
        assert!(!rt.state.last_event.is_empty());

        let stats_after = Arc::clone(&rt.state.stats);
        drop(rt);
        assert!(
            stats_after.tasks_stopped.load(Ordering::SeqCst),
            "bridge task cancelled and stopped on drop"
        );
    }

    #[test]
    fn tokio_bridge_bounded_queue_counts_backpressure_when_poll_paused() {
        let mut rt = headless();
        rt.frame(0.0);
        let stats = Arc::clone(&rt.state.stats);
        let start = Instant::now();
        while stats.dropped_full.load(Ordering::SeqCst) == 0
            && start.elapsed() < Duration::from_secs(3)
        {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(
            stats.dropped_full.load(Ordering::SeqCst) > 0,
            "bounded queue backpressure observed"
        );
        assert!(stats.produced.load(Ordering::SeqCst) >= BRIDGE_CAPACITY as u64);
        rt.frame(1.0 / 60.0);
        assert!(
            stats.received.load(Ordering::SeqCst) > 0,
            "poll drains bounded queue"
        );
    }
}
