//! Application state and typed shell interactions.
//!
//! View/poll live on the UI thread; state transitions here only touch in-memory data and submit
//! bounded typed commands to the Tokio bridge. No SQLite, TLS/socket or large-file work happens
//! in this module. All user-visible diagnostic strings are `RedactedText`.

use crate::bridge::{
    AppSnapshot, BackendErrorKind, BridgeBackend, BridgeCommand, BridgeConfig, BridgeCounters,
    BridgeEvent, BridgeShutdownReport, BridgeStatsSnapshot, BridgeSubmitError, ConnectionState,
    EngineBridge, OperationKind, OperationOutcome,
};
use crate::diagnostics::{
    DiagLevel, DiagnosticsState, SharedLatency, StatusDocument, new_shared_latency,
    write_status_file,
};
use crate::engine_backend::{EngineBackend, EngineBackendOptions};
use crate::navigation::NavRoute;
use crate::redaction::RedactedText;
use crate::traffic::{
    DEFAULT_TRAFFIC_PAGE_LIMIT, TrafficFilter, TrafficQueryKind, TrafficUiState, build_curl_command,
};
use rune::TextEdit;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const MAX_TOASTS: usize = 8;
const INITIAL_DRAFT: &str = "你好，ProxyBot！\n第一行中文输入测试";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Starting,
    Running,
    Closing,
    Stopped,
    Dropped,
    Failed,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Closing => "closing",
            Self::Stopped => "stopped",
            Self::Dropped => "dropped",
            Self::Failed => "failed",
        }
    }

    pub fn is_closing_or_terminal(self) -> bool {
        matches!(
            self,
            Self::Closing | Self::Stopped | Self::Dropped | Self::Failed
        )
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub bridge: BridgeConfig,
    pub data_dir: PathBuf,
    pub proxy_port: u16,
    pub transparent_port: u16,
    pub web_port: u16,
    pub ca_port: u16,
    pub bind_lan: bool,
    pub auto_exit_ms: Option<u64>,
    pub status_file: Option<PathBuf>,
    pub initial_route: NavRoute,
    pub traffic_page_limit: usize,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bridge: BridgeConfig::default(),
            data_dir: proxybot_engine::platform::data_dir(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 0,
            ca_port: 0,
            bind_lan: true,
            auto_exit_ms: None,
            status_file: None,
            initial_route: NavRoute::Traffic,
            traffic_page_limit: DEFAULT_TRAFFIC_PAGE_LIMIT,
        }
    }
}

impl AppConfig {
    pub fn from_env() -> Self {
        let env_u64 = |name: &str| -> Option<u64> {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
        };
        let env_u16 = |name: &str| -> Option<u16> {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
        };
        let heartbeat_ms =
            env_u64("PB2_SPIKE_HEARTBEAT_MS").unwrap_or(crate::bridge::DEFAULT_HEARTBEAT_MS);
        let mut bridge = BridgeConfig::default().with_heartbeat_ms(heartbeat_ms);
        if let Some(value) = env_u64("PB2_BRIDGE_EVENT_CAPACITY") {
            bridge = bridge.with_event_capacity(value as usize);
        }
        if let Some(value) = env_u64("PB2_BRIDGE_COMMAND_CAPACITY") {
            bridge = bridge.with_command_capacity(value as usize);
        }
        if let Some(value) = env_u64("PB2_TRAFFIC_ROWS") {
            bridge = bridge.with_traffic_rows(value as usize);
        }
        if let Some(value) = env_u64("PB2_BRIDGE_REFRESH_DELAY_MS") {
            bridge = bridge.with_refresh_delay_ms(value);
        }
        if let Some(value) = env_u64("PB2_BRIDGE_RECONNECT_DELAY_MS") {
            bridge = bridge.with_reconnect_delay_ms(value);
        }
        if let Some(value) = env_u64("PB2_WORKER_EVENT_REFRESH_MS") {
            bridge = bridge.with_worker_event_refresh_ms(value);
        }
        let data_dir = std::env::var_os("PB2_DATA_DIR")
            .or_else(|| std::env::var_os("PROXYBOT_DATA_DIR"))
            .map(PathBuf::from)
            .unwrap_or_else(proxybot_engine::platform::data_dir);
        let initial_route = std::env::var("PB2_INITIAL_ROUTE")
            .ok()
            .and_then(|value| NavRoute::from_id(&value))
            .unwrap_or(NavRoute::Traffic);
        let bind_lan = !matches!(
            std::env::var("PB2_BIND_LOOPBACK").ok().as_deref(),
            Some("1") | Some("true") | Some("TRUE")
        );
        Self {
            bridge,
            data_dir,
            proxy_port: env_u16("PB2_PROXY_PORT").unwrap_or(8088),
            transparent_port: env_u16("PB2_TRANSPARENT_PORT").unwrap_or(8089),
            web_port: env_u16("PB2_WEB_PORT").unwrap_or(0),
            ca_port: env_u16("PB2_CA_PORT").unwrap_or(0),
            bind_lan,
            auto_exit_ms: env_u64("PB2_SPIKE_EXIT_AFTER_MS"),
            status_file: std::env::var_os("PB2_SPIKE_STATUS_FILE").map(PathBuf::from),
            initial_route,
            traffic_page_limit: env_u64("PB2_TRAFFIC_PAGE_LIMIT")
                .map(|value| value.clamp(1, 1000) as usize)
                .unwrap_or(DEFAULT_TRAFFIC_PAGE_LIMIT),
        }
    }

    pub fn engine_options(&self) -> EngineBackendOptions {
        EngineBackendOptions::new(
            self.data_dir.clone(),
            self.proxy_port,
            self.transparent_port,
            self.web_port,
            self.ca_port,
            self.bind_lan,
            self.bridge.traffic_rows,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SnapshotState {
    #[default]
    Loading,
    Ready(Box<AppSnapshot>),
    Error(RedactedText),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub message: RedactedText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAction {
    ClearTraffic,
}

impl ConfirmAction {
    pub fn title(self) -> &'static str {
        match self {
            Self::ClearTraffic => "确认清除全部流量？",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::ClearTraffic => {
                "这是危险操作：将请求后台清除当前捕获的流量记录（真实 Engine/SQLite ClearCaptures）。取消不会产生任何副作用。"
            }
        }
    }

    pub fn confirm_label(self) -> &'static str {
        match self {
            Self::ClearTraffic => "确认清除",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmDialog {
    pub action: ConfirmAction,
    pub title: String,
    pub detail: RedactedText,
    pub confirm_label: String,
    pub cancel_label: String,
}

impl ConfirmDialog {
    pub fn new(action: ConfirmAction) -> Self {
        Self {
            action,
            title: action.title().into(),
            detail: RedactedText::new(action.detail()),
            confirm_label: action.confirm_label().into(),
            cancel_label: "取消".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OperationState {
    #[default]
    Idle,
    Pending {
        kind: OperationKind,
    },
    Completed {
        kind: OperationKind,
        message: RedactedText,
    },
    Cancelled {
        kind: OperationKind,
    },
    Failed {
        kind: OperationKind,
        message: RedactedText,
    },
}

impl OperationState {
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Pending { .. })
    }

    pub fn pending_kind(&self) -> Option<OperationKind> {
        match self {
            Self::Pending { kind } => Some(*kind),
            _ => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Idle => "空闲".into(),
            Self::Pending { kind } => format!("进行中：{}", kind.label()),
            Self::Completed { kind, message } => format!("{}完成：{message}", kind.label()),
            Self::Cancelled { kind } => format!("{}已取消", kind.label()),
            Self::Failed { kind, message } => format!("{}失败：{message}", kind.label()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct LifecycleState {
    pub phase: Phase,
    pub started_at: Instant,
    pub setup_ms: u64,
    pub first_poll_ms: u64,
    pub exit_requested: bool,
    pub quit_cleanup_count: u32,
    pub bridge_closed: bool,
    pub bridge_joined: bool,
    pub window_size: (f32, f32),
    pub shutdown_report: Option<BridgeShutdownReport>,
}

impl LifecycleState {
    fn new() -> Self {
        Self {
            phase: Phase::Starting,
            started_at: Instant::now(),
            setup_ms: 0,
            first_poll_ms: 0,
            exit_requested: false,
            quit_cleanup_count: 0,
            bridge_closed: false,
            bridge_joined: false,
            window_size: (920.0, 720.0),
            shutdown_report: None,
        }
    }
}

pub struct TrafficFilterDraft {
    pub q: TextEdit,
    pub host: TextEdit,
    pub path: TextEdit,
    pub app: TextEdit,
    pub method: TextEdit,
    pub status: TextEdit,
    pub source: TextEdit,
}

impl Default for TrafficFilterDraft {
    fn default() -> Self {
        Self {
            q: TextEdit::new(""),
            host: TextEdit::new(""),
            path: TextEdit::new(""),
            app: TextEdit::new(""),
            method: TextEdit::new(""),
            status: TextEdit::new(""),
            source: TextEdit::new(""),
        }
    }
}

impl TrafficFilterDraft {
    pub fn to_filter(&self) -> TrafficFilter {
        TrafficFilter {
            q: self.q.text.trim().to_string(),
            host: self.host.text.trim().to_string(),
            path: self.path.text.trim().to_string(),
            app: self.app.text.trim().to_string(),
            method: self.method.text.trim().to_string(),
            status: self.status.text.trim().to_string(),
            source: self.source.text.trim().to_string(),
        }
    }
}

pub struct AppState {
    pub route: NavRoute,
    pub dark: bool,
    pub draft: TextEdit,
    pub snapshot: SnapshotState,
    pub bridge: Option<EngineBridge>,
    pending_backend: Option<Box<dyn BridgeBackend>>,
    pub stats: Arc<BridgeCounters>,
    pub config: AppConfig,
    pub diagnostics: DiagnosticsState,
    pub toasts: VecDeque<Toast>,
    next_toast_id: u64,
    pub toast_count: u64,
    pub dialog: Option<ConfirmDialog>,
    pub operation: OperationState,
    pub connection: ConnectionState,
    pub last_event: RedactedText,
    pub last_error: Option<RedactedText>,
    pub error_kind: Option<BackendErrorKind>,
    pub last_rejection: Option<RedactedText>,
    pub event_count: u64,
    pub navigate_count: u64,
    pub diagnostics_copy_count: u64,
    pub draft_copy_count: u64,
    pub draft_paste_count: u64,
    pub lifecycle: LifecycleState,
    pub latency: SharedLatency,
    pub traffic: TrafficUiState,
    pub traffic_filter_draft: TrafficFilterDraft,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(AppConfig::from_env())
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.traffic.clear_sensitive();
        if let Some(mut bridge) = self.bridge.take() {
            let report = bridge.shutdown();
            self.lifecycle.bridge_joined = report.joined;
            self.lifecycle.bridge_closed = report.bridge_closed;
            self.lifecycle.shutdown_report = Some(report);
        }
        if self.lifecycle.phase != Phase::Stopped {
            self.lifecycle.phase = Phase::Dropped;
        }
    }
}

impl AppState {
    /// Production constructor: always wires the real `proxybot-engine`
    /// backend (profile lease/store/runtime); there is no mock fallback.
    pub fn new(config: AppConfig) -> Self {
        let backend = EngineBackend::new(config.engine_options());
        Self::with_backend_inner(config, backend)
    }

    #[cfg(test)]
    pub fn with_backend<B: BridgeBackend + 'static>(config: AppConfig, backend: B) -> Self {
        Self::with_backend_inner(config, backend)
    }

    fn with_backend_inner<B: BridgeBackend + 'static>(config: AppConfig, backend: B) -> Self {
        let stats = Arc::new(BridgeCounters::default());
        let traffic = TrafficUiState::new(config.bridge.traffic_rows, config.traffic_page_limit);
        let mut state = Self {
            route: config.initial_route,
            dark: false,
            draft: TextEdit::new(INITIAL_DRAFT),
            snapshot: SnapshotState::Loading,
            bridge: None,
            pending_backend: Some(Box::new(backend)),
            stats,
            config,
            diagnostics: DiagnosticsState::default(),
            toasts: VecDeque::new(),
            next_toast_id: 1,
            toast_count: 0,
            dialog: None,
            operation: OperationState::Idle,
            connection: ConnectionState::Connecting,
            last_event: RedactedText::from_trusted_safe("none"),
            last_error: None,
            error_kind: None,
            last_rejection: None,
            event_count: 0,
            navigate_count: 0,
            diagnostics_copy_count: 0,
            draft_copy_count: 0,
            draft_paste_count: 0,
            lifecycle: LifecycleState::new(),
            latency: new_shared_latency(),
            traffic,
            traffic_filter_draft: TrafficFilterDraft::default(),
        };
        state.diagnostics.push(
            DiagLevel::Info,
            "Rune shell initialized (real proxybot-engine backend)",
        );
        state
    }

    pub fn bridge_stats(&self) -> BridgeStatsSnapshot {
        let queue_len = self
            .bridge
            .as_ref()
            .map_or(0, |bridge| bridge.queue().len());
        self.stats.snapshot(queue_len)
    }

    pub fn draft_text(&self) -> &str {
        &self.draft.text
    }

    pub fn note_input(&self, at: Option<Instant>) {
        let mut stats = self
            .latency
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        stats.note_input(at);
    }

    /// Handler-side fallback timestamp. For native input Rune's
    /// `FrameEncoded::input_to_frame` is authoritative and clears this pending
    /// sample. For synthetic `--window-script`/headless input, `Tx::input_time`
    /// is the script's scheduled timestamp; fall back to actual handler dispatch
    /// time so harness timer jitter is not counted as application UI latency.
    pub fn note_input_event(&self, tx_time: Option<Instant>) {
        let _ = tx_time;
        self.note_input(Some(Instant::now()));
    }

    pub fn bridge_running(&self) -> bool {
        self.bridge.as_ref().is_some_and(EngineBridge::is_running)
    }

    pub fn is_closing(&self) -> bool {
        self.lifecycle.phase.is_closing_or_terminal()
    }

    pub fn traffic_row_count(&self) -> usize {
        self.traffic.rendered_row_count()
    }

    pub fn add_toast(&mut self, kind: ToastKind, message: impl AsRef<str>) {
        let toast = Toast {
            id: self.next_toast_id,
            kind,
            message: RedactedText::new(message),
        };
        self.next_toast_id = self.next_toast_id.saturating_add(1);
        self.toast_count = self.toast_count.saturating_add(1);
        if self.toasts.len() >= MAX_TOASTS {
            self.toasts.pop_front();
        }
        self.toasts.push_back(toast);
    }

    pub fn dismiss_toast(&mut self, id: u64) -> bool {
        if let Some(index) = self.toasts.iter().position(|toast| toast.id == id) {
            self.toasts.remove(index);
            true
        } else {
            false
        }
    }

    fn record_rejection(&mut self, reason: impl AsRef<str>) {
        let text = RedactedText::new(reason.as_ref());
        self.last_rejection = Some(text.clone());
        self.last_event = text.clone();
        self.add_toast(ToastKind::Warning, text.as_str());
        self.diagnostics.push(DiagLevel::Warning, text.as_str());
    }

    fn record_error(&mut self, context: &str, error: &BridgeSubmitError) {
        let message = RedactedText::new(format!("{context}：{}", error.label()));
        self.last_error = Some(message.clone());
        self.last_rejection = Some(message.clone());
        self.last_event = message.clone();
        self.add_toast(ToastKind::Error, message.as_str());
        self.diagnostics.push(DiagLevel::Error, message.as_str());
    }

    pub fn navigate_to(&mut self, route: NavRoute) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：导航请求已拒绝");
            return false;
        }
        if route != NavRoute::Traffic {
            self.traffic.clear_sensitive();
        }
        self.route = route;
        self.navigate_count = self.navigate_count.saturating_add(1);
        let text = RedactedText::from_trusted_safe(format!("nav: {}", route.title()));
        self.last_event = text.clone();
        self.diagnostics.push(DiagLevel::Info, text.as_str());
        true
    }

    pub fn toggle_theme(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：主题切换已拒绝");
            return false;
        }
        let current = if self.dark {
            crate::theme::ThemeMode::Dark
        } else {
            crate::theme::ThemeMode::Light
        };
        let next = current.toggled();
        self.dark = next.is_dark();
        self.last_event = RedactedText::from_trusted_safe(format!("theme: {}", next.label()));
        true
    }

    pub fn open_clear_traffic_confirm(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：危险操作已拒绝");
            return false;
        }
        if self.connection != ConnectionState::Connected {
            self.record_rejection(format!(
                "当前未连接（{}），无法打开清除确认",
                self.connection.label()
            ));
            return false;
        }
        self.dialog = Some(ConfirmDialog::new(ConfirmAction::ClearTraffic));
        self.last_event = RedactedText::from_trusted_safe("confirm: clear traffic opened");
        true
    }

    pub fn cancel_dialog(&mut self) -> bool {
        if self.dialog.take().is_some() {
            self.last_event = RedactedText::from_trusted_safe("confirm: cancelled");
            true
        } else {
            self.record_rejection("当前没有待确认的危险操作");
            false
        }
    }

    pub fn confirm_dialog(&mut self) -> bool {
        let Some(dialog) = self.dialog.take() else {
            self.record_rejection("当前没有待确认的危险操作");
            return false;
        };
        match dialog.action {
            ConfirmAction::ClearTraffic => self.request_clear_traffic(),
        }
    }

    fn begin_pending(&mut self, kind: OperationKind, event: &str) {
        self.operation = OperationState::Pending { kind };
        self.last_rejection = None;
        self.last_event = RedactedText::from_trusted_safe(event);
        self.diagnostics.push(DiagLevel::Info, event);
    }

    pub fn request_clear_traffic(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：清除流量已拒绝");
            return false;
        }
        if let Some(kind) = self.operation.pending_kind() {
            let error = BridgeSubmitError::OperationInProgress { kind };
            self.record_rejection(error.label());
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("清除流量", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(BridgeCommand::ClearTraffic) {
            Ok(()) => {
                self.begin_pending(OperationKind::ClearTraffic, "clear traffic submitted");
                true
            }
            Err(error) => {
                self.record_error("清除流量", &error);
                false
            }
        }
    }

    pub fn request_refresh(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：刷新已拒绝");
            return false;
        }
        if let Some(kind) = self.operation.pending_kind() {
            let error = BridgeSubmitError::OperationInProgress { kind };
            self.record_rejection(error.label());
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("刷新", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(BridgeCommand::Refresh) {
            Ok(()) => {
                self.begin_pending(OperationKind::Refresh, "refresh submitted");
                self.traffic.pending_snapshot_refresh = true;
                true
            }
            Err(error) => {
                self.record_error("刷新", &error);
                false
            }
        }
    }

    pub fn cancel_operation(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：取消请求已拒绝");
            return false;
        }
        if !self.operation.is_pending() {
            let error = BridgeSubmitError::NoOperationInProgress;
            self.record_rejection(error.label());
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("取消操作", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(BridgeCommand::CancelOperation) {
            Ok(()) => {
                self.last_event = RedactedText::from_trusted_safe("cancel requested");
                true
            }
            Err(error) => {
                self.record_error("取消操作", &error);
                false
            }
        }
    }

    pub fn disconnect(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：断开请求已拒绝");
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("断开连接", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(BridgeCommand::Disconnect) {
            Ok(()) => {
                self.last_event = RedactedText::from_trusted_safe("disconnect requested");
                true
            }
            Err(error) => {
                self.record_error("断开连接", &error);
                false
            }
        }
    }

    pub fn reconnect(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：重连请求已拒绝");
            return false;
        }
        if let Some(kind) = self.operation.pending_kind() {
            let error = BridgeSubmitError::OperationInProgress { kind };
            self.record_rejection(error.label());
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("重连", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(BridgeCommand::Reconnect) {
            Ok(()) => {
                self.begin_pending(OperationKind::Reconnect, "reconnect submitted");
                true
            }
            Err(error) => {
                self.record_error("重连", &error);
                false
            }
        }
    }

    fn submit_traffic_query(&mut self, kind: TrafficQueryKind, limit: Option<usize>) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：流量查询已拒绝");
            return false;
        }
        let Some(request) = self.traffic.prepare_query(kind, limit) else {
            return false;
        };
        let Some(bridge) = &self.bridge else {
            self.traffic.loading = false;
            self.traffic.loading_older = false;
            self.traffic.active_request = None;
            self.traffic.older_request = None;
            self.traffic.error = Some(RedactedText::from_trusted_safe("桥接后台不可用"));
            return false;
        };
        match bridge.submit(BridgeCommand::TrafficQuery(request)) {
            Ok(()) => true,
            Err(error) => {
                if kind == TrafficQueryKind::Older {
                    self.traffic.loading_older = false;
                    self.traffic.older_request = None;
                } else {
                    self.traffic.loading = false;
                    self.traffic.active_request = None;
                }
                self.record_error("流量查询", &error);
                false
            }
        }
    }

    pub fn apply_traffic_filter(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：流量筛选请求已拒绝");
            return false;
        }
        let filter = self.traffic_filter_draft.to_filter();
        self.traffic.begin_filter(filter);
        self.last_event = RedactedText::from_trusted_safe("traffic filter applied");
        self.diagnostics
            .push(DiagLevel::Info, "traffic filter applied");
        let ok = self.submit_traffic_query(TrafficQueryKind::Filter, None);
        if ok {
            self.add_toast(ToastKind::Info, "流量筛选已应用");
        }
        ok
    }

    pub fn reset_traffic_filter(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：重置筛选已拒绝");
            return false;
        }
        self.traffic_filter_draft = TrafficFilterDraft::default();
        self.apply_traffic_filter()
    }

    pub fn request_traffic_refresh(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：刷新流量已拒绝");
            return false;
        }
        let ok = self.submit_traffic_query(TrafficQueryKind::ManualRefresh, None);
        if ok {
            self.last_event = RedactedText::from_trusted_safe("traffic manual refresh requested");
        }
        ok
    }

    pub fn request_traffic_older(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：加载更早流量已拒绝");
            return false;
        }
        if self.traffic.loading_older {
            self.record_rejection("正在加载更早流量，请稍候");
            return false;
        }
        if self.traffic.next_cursor.is_none() {
            self.record_rejection("没有更早的历史流量可加载");
            return false;
        }
        let ok = self.submit_traffic_query(TrafficQueryKind::Older, None);
        if ok {
            self.last_event = RedactedText::from_trusted_safe("traffic older page requested");
        }
        ok
    }

    pub fn select_traffic_row(&mut self, id: u64) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：详情请求已拒绝");
            return false;
        }
        let request = self.traffic.prepare_detail(id);
        let Some(bridge) = &self.bridge else {
            self.traffic.detail_loading = false;
            self.traffic.detail_request = None;
            self.traffic.detail_error = Some(RedactedText::from_trusted_safe("桥接后台不可用"));
            return false;
        };
        match bridge.submit(BridgeCommand::TrafficDetail(request)) {
            Ok(()) => {
                self.last_event =
                    RedactedText::from_trusted_safe(format!("detail requested #{id}"));
                true
            }
            Err(error) => {
                self.traffic.detail_loading = false;
                self.traffic.detail_request = None;
                self.record_error("流量详情", &error);
                false
            }
        }
    }

    pub fn close_traffic_detail(&mut self) -> bool {
        self.traffic.close_detail();
        self.last_event = RedactedText::from_trusted_safe("traffic detail closed");
        true
    }

    pub fn toggle_traffic_pause(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：暂停切换已拒绝");
            return false;
        }
        let paused = !self.traffic.paused;
        self.traffic.set_paused(paused);
        if paused {
            self.last_event =
                RedactedText::from_trusted_safe("traffic UI updates paused (capture continues)");
            self.add_toast(
                ToastKind::Info,
                "已暂停 UI 更新（冻结视图）；捕获仍在继续，恢复后会刷新补齐",
            );
        } else {
            self.last_event = RedactedText::from_trusted_safe("traffic UI updates resumed");
            self.add_toast(ToastKind::Success, "已恢复实时更新，正在刷新补齐");
            let _ = self.submit_traffic_query(TrafficQueryKind::ManualRefresh, None);
        }
        true
    }

    pub fn request_traffic_export_har(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：HAR 导出已拒绝");
            return false;
        }
        let request = self.traffic.prepare_export(None);
        let Some(bridge) = &self.bridge else {
            self.traffic.export_loading = false;
            self.traffic.export_request = None;
            self.traffic.export_error = Some(RedactedText::from_trusted_safe("桥接后台不可用"));
            return false;
        };
        match bridge.submit(BridgeCommand::TrafficExport(request)) {
            Ok(()) => {
                self.last_event = RedactedText::from_trusted_safe("HAR export requested");
                self.add_toast(
                    ToastKind::Info,
                    "已请求导出 HAR（显式操作，内容仅在导出面板显示）",
                );
                true
            }
            Err(error) => {
                self.traffic.export_loading = false;
                self.traffic.export_request = None;
                self.record_error("HAR 导出", &error);
                false
            }
        }
    }

    pub fn copy_traffic_export_to(&mut self, tx: &mut rune::Tx) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：复制 HAR 已拒绝");
            return false;
        }
        let Some(content) = self
            .traffic
            .export
            .as_ref()
            .map(|export| export.content.clone())
        else {
            self.record_rejection("当前没有可复制的 HAR 导出结果");
            return false;
        };
        tx.copy(content);
        self.last_event = RedactedText::from_trusted_safe("HAR export copied (explicit)");
        self.add_toast(ToastKind::Success, "HAR 已请求复制到剪贴板");
        true
    }

    pub fn copy_traffic_curl_to(&mut self, tx: &mut rune::Tx) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：复制 cURL 已拒绝");
            return false;
        }
        let result = self
            .traffic
            .detail()
            .map(|detail| build_curl_command(detail, "sh"));
        match result {
            Some(Ok(command)) => {
                tx.copy(command);
                self.last_event = RedactedText::from_trusted_safe("cURL copied (explicit detail)");
                self.add_toast(
                    ToastKind::Success,
                    "已请求复制 cURL（敏感内容不写入日志/状态）",
                );
                true
            }
            Some(Err(error)) => {
                let message = RedactedText::new(format!("cURL 生成失败：{error}"));
                self.last_error = Some(message.clone());
                self.last_event = message.clone();
                self.add_toast(ToastKind::Error, message.as_str());
                false
            }
            None => {
                self.record_rejection("当前没有选中的请求详情");
                false
            }
        }
    }

    pub fn copy_diagnostics_to(&mut self, tx: &mut rune::Tx) {
        if self.is_closing() {
            self.record_rejection("关闭中：诊断复制已拒绝");
            return;
        }
        let text = self.diagnostics_copy_text();
        tx.copy(text);
        self.diagnostics.mark_copied();
        self.diagnostics_copy_count = self.diagnostics.copy_count();
        self.last_event = RedactedText::from_trusted_safe("diagnostics copied (redacted)");
        self.add_toast(ToastKind::Success, "诊断信息已复制（已脱敏）");
    }

    pub fn diagnostics_summary(&self) -> String {
        let stats = self.bridge_stats();
        let tc = self.traffic.counters();
        let latency = self
            .latency
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let input = latency.input_to_frame();
        let update = latency.update();
        format!(
            concat!(
                "phase={} route={} dark={} connection={} operation={} dialog_open={}\n",
                "bridge_running={} queue_capacity={} queue_len={} peak_queue={} produced={} coalesced={} dropped_full={} received={}\n",
                "commands_submitted={} commands_accepted={} commands_rejected={} operations_started={} completed={} failed={} cancelled={} rejected={} reconnects={}\n",
                "tasks_started={} tasks_stopped={} bridge_joined={} quit_cleanup_count={}\n",
                "setup_ms={} first_poll_ms={} frames={} input_to_frame_p95_ms={:.3} update_p95_ms={:.3} encode_p95_ms={:.3}\n",
                "backend=proxybot-engine (real Engine/Store/ProfileLease/CaptureRuntime; worker thread)\n",
                "profile_owner_boundary=UI thread does not open SQLite/CA/listeners; bridge-owned guard releases D2 ProfileLease after join\n",
                "traffic_rows={} total={} live_received={} inserted={} filtered={} duplicates={} overflow={} pending={} cache_entries={} cache_bytes={} paused={} gap={} filter_active={}\n",
                "redaction=all diagnostics/toasts/status/logs redacted; no draft/body content included"
            ),
            self.lifecycle.phase.label(),
            self.route.id(),
            self.dark,
            self.connection.label(),
            self.operation.label(),
            self.dialog.is_some(),
            self.bridge_running(),
            self.config.bridge.event_capacity,
            stats.queue_len,
            stats.peak_queue,
            stats.produced,
            stats.coalesced,
            stats.dropped_full,
            stats.received,
            stats.commands_submitted,
            stats.commands_accepted,
            stats.commands_rejected,
            stats.operations_started,
            stats.operations_completed,
            stats.operations_failed,
            stats.operations_cancelled,
            stats.operations_rejected,
            stats.reconnects,
            stats.tasks_started,
            stats.tasks_stopped,
            self.lifecycle.bridge_joined,
            self.lifecycle.quit_cleanup_count,
            self.lifecycle.setup_ms,
            self.lifecycle.first_poll_ms,
            latency.frames(),
            input.p95_ms,
            update.p95_ms,
            latency.encode().p95_ms,
            tc.loaded_rows,
            tc.total,
            tc.live_received,
            tc.live_inserted,
            tc.live_filtered,
            tc.live_duplicates,
            tc.live_overflow,
            tc.pending_live,
            tc.cache_entries,
            tc.cache_bytes,
            self.traffic.paused,
            self.traffic.stream_gap,
            self.traffic.filter.active(),
        )
    }

    pub fn diagnostics_copy_text(&self) -> String {
        self.diagnostics.render(self.diagnostics_summary())
    }

    pub fn apply_bridge_events(&mut self, max: usize) -> bool {
        let Some(bridge) = &self.bridge else {
            return false;
        };
        let events = bridge.poll_events(max);
        let mut changed = false;
        for event in events {
            changed |= self.apply_bridge_event(event);
        }
        let dropped_total = self.stats.snapshot(0).dropped_full;
        if self.traffic.note_dropped_full(dropped_total) {
            self.last_event = RedactedText::from_trusted_safe(
                "traffic stream gap detected (bridge queue dropped events); refresh to backfill",
            );
            changed = true;
        }
        changed
    }

    pub fn apply_bridge_event(&mut self, event: BridgeEvent) -> bool {
        match event {
            BridgeEvent::Snapshot(snapshot) => {
                let revision = snapshot.revision;
                self.snapshot = SnapshotState::Ready(snapshot);
                self.error_kind = None;
                self.event_count = self.event_count.saturating_add(1);
                self.last_event =
                    RedactedText::from_trusted_safe(format!("snapshot rev {revision}"));
                self.diagnostics
                    .push(DiagLevel::Info, format!("snapshot rev {revision}"));
                if self.traffic.pending_snapshot_refresh
                    && !self.traffic.loading
                    && !self.is_closing()
                {
                    self.traffic.pending_snapshot_refresh = false;
                    let _ = self.submit_traffic_query(TrafficQueryKind::ManualRefresh, None);
                }
                true
            }
            BridgeEvent::SnapshotError { kind, message } => {
                self.snapshot = SnapshotState::Error(message.clone());
                self.error_kind = Some(kind);
                self.last_error = Some(message.clone());
                self.last_event = message.clone();
                self.event_count = self.event_count.saturating_add(1);
                self.add_toast(ToastKind::Error, format!("快照加载失败：{message}"));
                self.diagnostics
                    .push(DiagLevel::Error, format!("snapshot error: {message}"));
                true
            }
            BridgeEvent::Heartbeat { seq } => {
                self.event_count = seq;
                self.last_event =
                    RedactedText::from_trusted_safe(format!("tokio heartbeat #{seq}"));
                true
            }
            BridgeEvent::Metrics(metrics) => {
                self.event_count = self.event_count.saturating_add(1);
                self.last_event =
                    RedactedText::from_trusted_safe(format!("metrics #{}", metrics.seq));
                true
            }
            BridgeEvent::Connection { state, reason } => {
                let previous = self.connection;
                self.connection = state;
                let text = match &reason {
                    Some(reason) => {
                        RedactedText::new(format!("connection {}: {reason}", state.label()))
                    }
                    None => {
                        RedactedText::from_trusted_safe(format!("connection {}", state.label()))
                    }
                };
                self.last_event = text.clone();
                self.diagnostics.push(DiagLevel::Info, text.as_str());
                match state {
                    ConnectionState::Disconnected => {
                        self.traffic.clear_sensitive();
                        if let Some(reason) = reason {
                            self.last_error = Some(reason.clone());
                        }
                        if previous != ConnectionState::Disconnected {
                            self.add_toast(ToastKind::Error, text.as_str());
                        }
                    }
                    ConnectionState::Reconnecting => {
                        if previous != ConnectionState::Reconnecting {
                            self.add_toast(ToastKind::Info, text.as_str());
                        }
                    }
                    ConnectionState::Connected => {
                        self.last_error = None;
                        self.error_kind = None;
                        if previous != ConnectionState::Connecting
                            && previous != ConnectionState::Connected
                        {
                            self.add_toast(ToastKind::Success, "连接已恢复");
                        }
                        if previous != ConnectionState::Connected && !self.is_closing() {
                            if !self.traffic.loaded_once && !self.traffic.loading {
                                let _ = self.submit_traffic_query(TrafficQueryKind::Initial, None);
                            } else if self.traffic.loaded_once && !self.traffic.loading {
                                let _ = self
                                    .submit_traffic_query(TrafficQueryKind::ManualRefresh, None);
                            }
                        }
                    }
                    ConnectionState::Closing | ConnectionState::Closed => {
                        self.traffic.clear_sensitive();
                    }
                    ConnectionState::Connecting => {}
                }
                true
            }
            BridgeEvent::Operation {
                id: _,
                kind,
                outcome,
            } => match outcome {
                OperationOutcome::Completed { message } => {
                    if kind == OperationKind::ClearTraffic {
                        self.traffic.clear_after_clear_captures();
                    }
                    self.operation = OperationState::Completed {
                        kind,
                        message: message.clone(),
                    };
                    self.last_event = RedactedText::new(format!(
                        "operation {} completed: {message}",
                        kind.label()
                    ));
                    self.add_toast(
                        ToastKind::Success,
                        format!("{}完成：{message}", kind.label()),
                    );
                    self.diagnostics
                        .push(DiagLevel::Success, format!("{} completed", kind.label()));
                    true
                }
                OperationOutcome::Cancelled => {
                    self.operation = OperationState::Cancelled { kind };
                    let text = format!("{}已取消", kind.label());
                    self.last_event = RedactedText::from_trusted_safe(&text);
                    self.add_toast(ToastKind::Warning, &text);
                    self.diagnostics.push(DiagLevel::Info, text);
                    true
                }
                OperationOutcome::Failed { message } => {
                    self.operation = OperationState::Failed {
                        kind,
                        message: message.clone(),
                    };
                    self.last_error = Some(message.clone());
                    let text = RedactedText::new(format!("{}失败：{message}", kind.label()));
                    self.last_event = text.clone();
                    self.add_toast(ToastKind::Error, text.as_str());
                    self.diagnostics.push(DiagLevel::Error, text.as_str());
                    true
                }
                OperationOutcome::Rejected { reason } => {
                    self.last_rejection = Some(reason.clone());
                    let text = RedactedText::new(format!("{}已拒绝：{reason}", kind.label()));
                    self.last_event = text.clone();
                    self.add_toast(ToastKind::Warning, text.as_str());
                    self.diagnostics.push(DiagLevel::Warning, text.as_str());
                    true
                }
            },
            BridgeEvent::TrafficQuery(response) => {
                let changed = self.traffic.apply_query_response(*response);
                if changed {
                    self.event_count = self.event_count.saturating_add(1);
                    if let Some(error) = self.traffic.error.clone() {
                        self.last_error = Some(error.clone());
                        self.last_event = error;
                    } else {
                        self.last_event = RedactedText::from_trusted_safe(format!(
                            "traffic query updated ({} rows)",
                            self.traffic.rows.len()
                        ));
                    }
                }
                changed
            }
            BridgeEvent::TrafficDetail(response) => {
                let changed = self.traffic.apply_detail_response(*response);
                if changed {
                    self.event_count = self.event_count.saturating_add(1);
                    if let Some(error) = self.traffic.detail_error.clone() {
                        self.last_error = Some(error.clone());
                        self.last_event = error;
                    } else {
                        self.last_event = RedactedText::from_trusted_safe("traffic detail loaded");
                    }
                }
                changed
            }
            BridgeEvent::TrafficExport(response) => {
                let changed = self.traffic.apply_export_response(*response);
                if changed {
                    self.event_count = self.event_count.saturating_add(1);
                    if let Some(error) = self.traffic.export_error.clone() {
                        self.last_error = Some(error.clone());
                        self.last_event = error;
                    } else if let Some(result) = &self.traffic.export {
                        self.last_event = RedactedText::from_trusted_safe(format!(
                            "HAR export ready ({} bytes)",
                            result.bytes
                        ));
                    }
                }
                changed
            }
            BridgeEvent::TrafficLive(batch) => {
                let outcome = self.traffic.apply_live_batch(batch);
                let changed = outcome.inserted > 0
                    || outcome.duplicates > 0
                    || outcome.filtered > 0
                    || outcome.overflow > 0
                    || outcome.pending_while_paused > 0;
                if changed {
                    self.event_count = self.event_count.saturating_add(1);
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "traffic live: +{} inserted, {} pending",
                        outcome.inserted, self.traffic.pending_live
                    ));
                }
                changed
            }
        }
    }

    pub fn shutdown_bridge(&mut self) -> Option<BridgeShutdownReport> {
        self.traffic.clear_sensitive();
        let mut bridge = self.bridge.take()?;
        let report = bridge.shutdown();
        self.lifecycle.bridge_joined = report.joined;
        self.lifecycle.bridge_closed = report.bridge_closed;
        self.lifecycle.shutdown_report = Some(report.clone());
        Some(report)
    }

    pub fn start_bridge(&mut self, waker: Option<rune::Waker>) -> Result<(), String> {
        if self.bridge.is_some() {
            return Ok(());
        }
        let Some(backend) = self.pending_backend.take() else {
            return Err("bridge backend already consumed".into());
        };
        let bridge = EngineBridge::start_with_counters(
            self.config.bridge.clone(),
            backend,
            waker,
            self.stats.clone(),
        )?;
        self.bridge = Some(bridge);
        Ok(())
    }

    pub fn latency_stats(&self) -> LatencyStatsSnapshot {
        let stats = self
            .latency
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        LatencyStatsSnapshot {
            frames: stats.frames(),
            input_to_frame: stats.input_to_frame(),
            update: stats.update(),
            encode: stats.encode(),
        }
    }

    pub fn status_document(&self, rune_rev: &str) -> StatusDocument {
        let stats = self.bridge_stats();
        let latency = self.latency_stats();
        let last_error = self
            .last_error
            .clone()
            .or_else(|| self.last_rejection.clone());
        let tc = self.traffic.counters();
        StatusDocument {
            rune_rev: rune_rev.into(),
            backend: "proxybot-engine".into(),
            backend_error_kind: self.error_kind.map(|kind| kind.label().to_string()),
            phase: self.lifecycle.phase.label().into(),
            route: self.route.id().into(),
            dark: self.dark,
            connection: self.connection.label().into(),
            operation: self.operation.label(),
            dialog_open: self.dialog.is_some(),
            draft_bytes: self.draft.text.len(),
            event_count: self.event_count,
            last_event: self.last_event.clone(),
            last_error,
            bridge_closed: self.lifecycle.bridge_closed,
            bridge_running: self.bridge_running(),
            bridge_joined: self.lifecycle.bridge_joined,
            quit_cleanup_count: self.lifecycle.quit_cleanup_count,
            produced: stats.produced,
            coalesced: stats.coalesced,
            dropped_full: stats.dropped_full,
            received: stats.received,
            enqueued: stats.enqueued,
            peak_queue: stats.peak_queue,
            queue_len: stats.queue_len,
            queue_capacity: self.config.bridge.event_capacity,
            commands_submitted: stats.commands_submitted,
            commands_accepted: stats.commands_accepted,
            commands_rejected: stats.commands_rejected,
            operations_started: stats.operations_started,
            operations_completed: stats.operations_completed,
            operations_failed: stats.operations_failed,
            operations_cancelled: stats.operations_cancelled,
            operations_rejected: stats.operations_rejected,
            reconnects: stats.reconnects,
            tasks_started: stats.tasks_started,
            tasks_stopped: stats.tasks_stopped,
            setup_ms: self.lifecycle.setup_ms,
            first_poll_ms: self.lifecycle.first_poll_ms,
            heartbeat_ms: self.config.bridge.heartbeat_ms,
            auto_exit_ms: self.config.auto_exit_ms,
            uptime_ms: self.lifecycle.started_at.elapsed().as_millis() as u64,
            window_width: self.lifecycle.window_size.0,
            window_height: self.lifecycle.window_size.1,
            input_to_frame: latency.input_to_frame,
            update_ms: latency.update,
            encode_ms: latency.encode,
            frames: latency.frames,
            rune_cpu_first: std::env::var("RUNE_CPU_FIRST").unwrap_or_default(),
            rune_gpu_backend: std::env::var("RUNE_GPU_BACKEND").unwrap_or_default(),
            diagnostics_copy_count: self.diagnostics_copy_count,
            navigate_count: self.navigate_count,
            toast_count: self.toast_count,
            crash_redacted: self.diagnostics.crash_redacted(),
            crash_text: self.diagnostics.crash().cloned(),
            redacted_log_events: self.diagnostics.events().len(),
            traffic_loaded_rows: tc.loaded_rows as usize,
            traffic_total: tc.total,
            traffic_loading: self.traffic.loading || self.traffic.loading_older,
            traffic_paused: self.traffic.paused,
            traffic_stream_gap: self.traffic.stream_gap,
            traffic_filter_active: self.traffic.filter.active(),
            traffic_live_received: tc.live_received,
            traffic_live_inserted: tc.live_inserted,
            traffic_live_filtered: tc.live_filtered,
            traffic_live_duplicates: tc.live_duplicates,
            traffic_live_overflow: tc.live_overflow,
            traffic_pending_live: tc.pending_live,
            traffic_detail_cache_entries: tc.cache_entries as usize,
            traffic_detail_cache_bytes: tc.cache_bytes as usize,
            traffic_export_active: self.traffic.export.is_some(),
            traffic_export_bytes: self
                .traffic
                .export
                .as_ref()
                .map_or(0, |export| export.bytes),
        }
    }

    pub fn write_status_now(&self, rune_rev: &str) {
        let Some(path) = &self.config.status_file else {
            return;
        };
        let doc = self.status_document(rune_rev);
        let _ = write_status_file(path, &doc);
    }
}

#[derive(Debug, Clone)]
pub struct LatencyStatsSnapshot {
    pub frames: u64,
    pub input_to_frame: crate::diagnostics::SeriesSummary,
    pub update: crate::diagnostics::SeriesSummary,
    pub encode: crate::diagnostics::SeriesSummary,
}

impl LatencyStatsSnapshot {
    pub fn record_frame(
        shared: &SharedLatency,
        update_ms: Option<f64>,
        encode_ms: Option<f64>,
        input_to_frame: Option<std::time::Duration>,
        encoded_at: Option<Instant>,
    ) {
        let mut stats = shared
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        stats.record_frame_at(update_ms, encode_ms, input_to_frame, encoded_at);
    }
}
