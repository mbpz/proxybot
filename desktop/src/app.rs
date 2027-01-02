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
use crate::bundled_runtime::{RuntimeOverrides, resolve_installed_runtime};
use crate::d5_bridge::{
    D5BridgeEvent, D5DeviceCommandOutcome, D5DeviceData, D5DeviceRequest, D5GatewayStatusEvent,
    D5PeerAdminEvent,
};
use crate::d5_models::{D5DangerousAction, DeviceFilter, DevicesPage, GatewayPage, SetupPage};
use crate::diagnostics::{
    DiagLevel, DiagnosticsState, SharedLatency, StatusDocument, new_shared_latency,
    write_status_file,
};
use crate::engine_backend::{EngineBackend, EngineBackendOptions};
use crate::host_service::{
    DetailedProbeOutcome, HELPER_TRANSPARENT_PORT, HelperPaths, HostServiceAction,
    HostServiceController, HostServiceEvent, HostServiceExecutor, HostServicePorts,
    HostServiceState, HostServiceView, HostUiAction, QuitBehavior, RealHostSystem, RecoveryTrigger,
    ServiceFacts, ServiceOperationOutcome, default_bundled_versions, probe_host_service_detailed,
    reconcile_facts,
};
use crate::lan::usable_lan_ip;
use crate::macos_events::{
    HostRecoveryCoordinator, HostRecoveryEvent, HostRecoveryEventSource, HostRecoveryRuntime,
};
use crate::navigation::NavRoute;
use crate::product::{
    AccessMode, ModeCapabilities, ProductOverview, ProductSignals, TestState, UserAction, UserGoal,
    UserIssue, issue_for_error, overview as product_overview, select_mode,
};
use crate::redaction::RedactedText;
use crate::rules_presets::{
    ContentMode, DeviceScope, DeviceTarget, PresetState, RuleTransport, RulesPresets,
    gateway_devices_path,
};
use crate::traffic::{
    DEFAULT_TRAFFIC_PAGE_LIMIT, TrafficFilter, TrafficQueryKind, TrafficUiState, build_curl_command,
};
use crate::wizard::{
    DeviceKind, WizardFacts, WizardState, WizardView, build_view as build_wizard_view,
    load_or_new as load_or_new_wizard,
};
use proxybot_core::{DeviceTransport, TransportId};
use rune::TextEdit;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_TOASTS: usize = 8;
const CONNECTION_TEST_HOST: &str = "example.com";
const CONNECTION_TEST_WINDOW: Duration = Duration::from_secs(15);
const CONNECTION_TEST_RETRY: Duration = Duration::from_millis(350);
const CONNECTION_TEST_QUERY_LIMIT: usize = 10;
static CONNECTION_TEST_NONCE: AtomicU64 = AtomicU64::new(0);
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

/// Default public CA page port on Desktop. Non-privileged and aligned with the
/// Lite CA page default; `PB2_CA_PORT` may override it (including 0 to disable).
const DEFAULT_CA_PORT: u16 = 8090;

fn ca_port_from_env(raw: Option<&str>) -> u16 {
    raw.and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_CA_PORT)
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            bridge: BridgeConfig::default(),
            data_dir: proxybot_engine::platform::data_dir(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 0,
            ca_port: DEFAULT_CA_PORT,
            bind_lan: true,
            auto_exit_ms: None,
            status_file: None,
            initial_route: NavRoute::Home,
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
            .unwrap_or(NavRoute::Home);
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
            ca_port: ca_port_from_env(std::env::var("PB2_CA_PORT").ok().as_deref()),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    ClearTraffic,
    D5(D5DangerousAction),
}

impl ConfirmAction {
    pub fn title(&self) -> String {
        match self {
            Self::ClearTraffic => "确认清除全部流量？".into(),
            Self::D5(action) => format!("确认{}？", action.label()),
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::ClearTraffic => "这是危险操作：将请求后台清除当前捕获的流量记录（真实 Engine/SQLite ClearCaptures）。取消不会产生任何副作用。".into(),
            Self::D5(action) => format!(
                "这是危险操作：{}。将经类型化 Engine/bridge 命令执行，失败显示真实错误，取消不会产生任何副作用。",
                action.label()
            ),
        }
    }

    pub fn confirm_label(&self) -> String {
        match self {
            Self::ClearTraffic => "确认清除".into(),
            Self::D5(_) => "确认执行".into(),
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
            title: action.title(),
            detail: RedactedText::new(action.detail()),
            confirm_label: action.confirm_label(),
            cancel_label: "取消".into(),
            action,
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

/// One identifiable request target used to prove that a device really reached
/// this ProxyBot instance. The nonce is not a credential; it only prevents
/// unrelated background traffic from satisfying the connection test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionTestTarget {
    pub host: String,
    pub path: String,
    pub url: String,
}

impl ConnectionTestTarget {
    fn fresh() -> Self {
        let epoch_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let counter = CONNECTION_TEST_NONCE.fetch_add(1, Ordering::Relaxed);
        let path = format!("/proxybot-test-{epoch_ns:016x}-{counter:08x}");
        Self {
            host: CONNECTION_TEST_HOST.into(),
            url: format!("http://{CONNECTION_TEST_HOST}{path}"),
            path,
        }
    }

    /// Exact host/path matching is what prevents unrelated requests from
    /// turning a failed journey into a pass.
    fn observed_requests(&self, rows: &[crate::traffic::TrafficRow]) -> u64 {
        rows.iter()
            .filter(|row| {
                row.host
                    .trim()
                    .trim_end_matches('.')
                    .eq_ignore_ascii_case(&self.host)
                    && row.path == self.path
            })
            .count() as u64
    }
}

#[derive(Debug, Clone)]
struct PendingConnectionTest {
    target: ConnectionTestTarget,
    query_request_id: Option<u64>,
    next_query_at: Instant,
    deadline: Instant,
    attempts: u32,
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

/// User-facing rule preset view rendered by the Rules page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulePresetView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: String,
    pub limits: String,
    pub supported: bool,
    pub toggleable: bool,
    pub enabled: bool,
    pub state_label: String,
    pub unavailable_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceScopeOptionView {
    pub id: String,
    pub label: String,
    pub source_ip: String,
    pub selected: bool,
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
    /// One-frame progressive page reveal: after a route change the first encoded frame
    /// renders only the cheap shell (header/sidebar/title/summary); the heavy page body
    /// is built in the immediate follow-up frame(s). Gateway additionally splits its
    /// first full body into a primary status/Wi-Fi card frame followed by the
    /// advanced WireGuard card, doctor checks and detail lists one frame later.
    page_reveal_pending: bool,
    page_reveal_advancing: bool,
    page_reveal_gateway_primary: bool,
    pub diagnostics_copy_count: u64,
    pub draft_copy_count: u64,
    pub draft_paste_count: u64,
    pub lifecycle: LifecycleState,
    pub latency: SharedLatency,
    pub traffic: TrafficUiState,
    pub traffic_filter_draft: TrafficFilterDraft,
    pub d5_devices: DevicesPage,
    pub d5_gateway: GatewayPage,
    pub d5_setup: SetupPage,
    pub d5_device_rename: TextEdit,
    pub d5_device_notes: TextEdit,
    pub d5_peer_name: TextEdit,
    pub d5_peer_copy_count: u64,
    /// In-app getting-started guide modal visibility (UI-only, no secrets).
    pub guide_open: bool,
    /// First-open / Setup / Gateway guide prompt dismissal for this session.
    pub guide_prompt_dismissed: bool,
    /// Product goal/mode selected via automatic mode rules (MIN-94/95).
    pub product_goal: Option<UserGoal>,
    pub product_mode: AccessMode,
    pub product_mode_reason: &'static str,
    /// True after the user explicitly stopped service and restore completed.
    pub product_stopped: bool,
    /// Explicit connection-test result (never optimistic).
    pub product_test: TestState,
    /// Latest mapped user issue from a real backend error.
    pub product_issue: Option<UserIssue>,
    /// Last observed capture timestamp (ms) used for "最近捕获".
    pub product_last_capture_ms: Option<i64>,
    /// Source filter/config override selected in advanced settings only.
    pub product_mode_overridden: bool,
    /// Active onboarding wizard progress (non-secret) and whether its dialog is open.
    pub wizard: Option<WizardState>,
    pub wizard_open: bool,
    /// Set while a real "停止并恢复" request is in flight; cleared by the real
    /// Connection Disconnected event (never optimistically).
    pub product_stop_pending: bool,
    /// Targeted, bounded connection-test state. Only an exact test host/path
    /// match can complete it; refresh totals are deliberately not consulted.
    connection_test: Option<PendingConnectionTest>,
    /// Persisted user-facing rule presets backed by real engine policy (MIN-99).
    pub rules_presets: RulesPresets,
    /// Honest load/save error for presets (shown on Rules page).
    pub rules_presets_error: Option<String>,
    /// Bundled runtime verification result (MIN-96): real packaged installation
    /// check, cached at startup; missing/corrupt means "修复安装".
    pub runtime_ready: bool,
    pub runtime_error: Option<String>,
    /// App-managed helper/background service state machine (MIN-97).
    pub host_service: HostServiceController,
    /// Production macOS host-recovery event source + debounce/merge
    /// coordinator (MIN-97 T3); tests inject a fake source.
    pub(crate) recovery_events: Option<HostRecoveryRuntime>,
    /// Test-only record of recovery triggers dispatched through
    /// `apply_host_service_event`.
    #[cfg(test)]
    pub(crate) recovery_dispatch_log: Vec<RecoveryTrigger>,
    /// Test-only count of verified refreshes triggered by a helper
    /// re-registration observation.
    #[cfg(test)]
    pub(crate) recovery_refresh_count: u64,
}

/// Result of advancing a pending one-frame page reveal (see [`AppState::advance_page_reveal`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRevealStep {
    /// No route-change reveal is pending.
    Idle,
    /// This frame draws only the lightweight shell; schedule the immediate follow-up frame.
    ShellFrame,
    /// This frame draws the primary Gateway body (status + Wi-Fi card); the advanced
    /// card, doctor checks and detail lists follow on the next automatic frame.
    PartialFrame,
    /// The reveal completes: this frame draws the full page body.
    FullFrame,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(AppConfig::from_env())
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.traffic.clear_sensitive();
        self.clear_d5_sensitive();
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
        let (rules_presets, rules_presets_error) = match RulesPresets::load(&config.data_dir) {
            Ok(presets) => (presets, None),
            Err(error) => (
                RulesPresets::default(),
                Some(format!("规则配置读取失败：{error}")),
            ),
        };
        let (runtime_ready, runtime_error) =
            match resolve_installed_runtime(&RuntimeOverrides::none()) {
                Ok(_) => (true, None),
                Err(error) => (false, Some(error.detail().to_string())),
            };
        let host_service = {
            let mut controller = HostServiceController::new();
            let bundled = default_bundled_versions();
            let facts = ServiceFacts {
                platform_supported: cfg!(target_os = "macos"),
                installed: false,
                loaded: false,
                helper_reachable: false,
                gateway_running: false,
                installed_protocol_version: None,
                installed_helper_version: None,
                installed_runtime_version: None,
                bundled_helper_version: bundled.helper_version,
                bundled_runtime_version: bundled.runtime_version,
                residual: Default::default(),
            };
            let _ = reconcile_facts(&facts);
            controller.apply_probe(crate::host_service::ProbeOutcome::Observed(facts));
            controller
        };
        let stats = Arc::new(BridgeCounters::default());
        let traffic = TrafficUiState::new(config.bridge.traffic_rows, config.traffic_page_limit);
        let empty_sources = proxybot_core::SourceGroups {
            sources: Vec::new(),
            unknown_count: 0,
        };
        let d5_devices = DevicesPage::from_engine(&[], &empty_sources);
        let d5_gateway = GatewayPage::from_status(
            &proxybot_core::empty_gateway_status(true, "none", "stopped", None),
            0,
        );
        let d5_setup = SetupPage::from_setup(&empty_setup_info());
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
            page_reveal_pending: false,
            page_reveal_advancing: false,
            page_reveal_gateway_primary: false,
            diagnostics_copy_count: 0,
            draft_copy_count: 0,
            draft_paste_count: 0,
            lifecycle: LifecycleState::new(),
            latency: new_shared_latency(),
            traffic,
            traffic_filter_draft: TrafficFilterDraft::default(),
            d5_devices,
            d5_gateway,
            d5_setup,
            d5_device_rename: TextEdit::new(""),
            d5_device_notes: TextEdit::new(""),
            d5_peer_name: TextEdit::new(""),
            d5_peer_copy_count: 0,
            guide_open: false,
            guide_prompt_dismissed: false,
            product_goal: None,
            product_mode: AccessMode::HttpProxy,
            product_mode_reason: "尚未选择目标",
            product_stopped: false,
            product_test: TestState::NotRun,
            product_issue: None,
            product_last_capture_ms: None,
            product_mode_overridden: false,
            wizard: None,
            wizard_open: false,
            product_stop_pending: false,
            connection_test: None,
            rules_presets,
            rules_presets_error,
            runtime_ready,
            runtime_error,
            host_service,
            recovery_events: None,
            #[cfg(test)]
            recovery_dispatch_log: Vec::new(),
            #[cfg(test)]
            recovery_refresh_count: 0,
        };
        // Production startup probes the real SMAppService registration/helper
        // socket. Development/test executables not inside a `.app` bundle keep
        // the conservative initial state (no ObjC system call outside a bundle).
        if !cfg!(test) && state.in_app_bundle() {
            state.refresh_host_service();
        }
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
        let route_changed = route != self.route;
        if route != NavRoute::Traffic {
            self.traffic.clear_sensitive();
        }
        if route_changed {
            self.clear_d5_sensitive();
        }
        self.route = route;
        self.navigate_count = self.navigate_count.saturating_add(1);
        let text = RedactedText::from_trusted_safe(format!("nav: {}", route.title()));
        self.last_event = text.clone();
        self.diagnostics.push(DiagLevel::Info, text.as_str());
        self.load_d5_for_route(route);
        if route_changed {
            // Only heavy destinations (Gateway/Setup) paint the cheap route shell on
            // the input's encoded frame; Traffic/Devices keep their full page in that
            // frame. Poll clears the deferral on the immediate follow-up frame, which
            // builds the full body without any further input.
            self.page_reveal_pending = route.defers_page_body();
            self.page_reveal_advancing = false;
            self.page_reveal_gateway_primary = false;
        }
        true
    }

    /// Whether the page body is deferred for this frame (route-change shell frame).
    pub fn page_body_deferred(&self) -> bool {
        self.page_reveal_pending && !self.page_reveal_gateway_primary
    }

    /// Whether the current Gateway frame is the primary status/Wi-Fi body rendered
    /// before the advanced WireGuard card and doctor checks complete on the next frame.
    pub fn gateway_primary_only(&self) -> bool {
        self.page_reveal_gateway_primary
    }

    /// Advances a pending multi-frame page reveal. The first call marks the encoded
    /// shell frame and keeps the heavy body deferred; for Gateway the second call
    /// renders the primary status/Wi-Fi body and schedules one more frame; the final
    /// call clears the deferral so the same frame builds the complete page.
    pub fn advance_page_reveal(&mut self) -> PageRevealStep {
        if !self.page_reveal_pending {
            return PageRevealStep::Idle;
        }
        if !self.page_reveal_advancing {
            self.page_reveal_advancing = true;
            PageRevealStep::ShellFrame
        } else if self.route == NavRoute::Gateway && !self.page_reveal_gateway_primary {
            self.page_reveal_gateway_primary = true;
            PageRevealStep::PartialFrame
        } else {
            self.page_reveal_pending = false;
            self.page_reveal_advancing = false;
            self.page_reveal_gateway_primary = false;
            PageRevealStep::FullFrame
        }
    }

    // ------------------------------------------------------------------
    // Product layer (MIN-94/95/98): user goal → automatic mode, Home
    // overview, one primary action, connection test and onboarding wizard.
    // Everything here reads real state; nothing fakes success.
    // ------------------------------------------------------------------

    /// Real capabilities used by automatic mode selection. Unavailable or
    /// unverified facilities stay `false` (never optimistic).
    pub fn mode_capabilities(&self) -> ModeCapabilities {
        let setup = self.d5_setup.model();
        let lan = usable_lan_ip(&setup.lan_ip).or_else(|| match &self.snapshot {
            SnapshotState::Ready(snapshot) => usable_lan_ip(&snapshot.setup.lan_hint),
            _ => None,
        });
        let helper_authorized = matches!(
            self.host_service.state(),
            HostServiceState::Installed | HostServiceState::Running
        );
        ModeCapabilities {
            lan_ip_available: lan.is_some(),
            gateway_platform_supported: cfg!(target_os = "macos") && setup.gateway_supported,
            gateway_runtime_ready: self.runtime_ready,
            helper_authorized,
            wireguard_available: cfg!(target_os = "macos") && self.runtime_ready,
            client_can_set_proxy: None,
        }
    }

    /// Fill wizard facts from real shell/backend state (no invented addresses).
    pub fn wizard_facts(&self) -> WizardFacts {
        let setup = self.d5_setup.model();
        let snapshot_ready =
            matches!(self.snapshot, SnapshotState::Ready(_)) || setup.proxy_port != 0;
        let lan_ip = usable_lan_ip(&setup.lan_ip).unwrap_or_default();
        let ca_available =
            setup.ca_port != 0 && !setup.ca_page_url.trim().is_empty() && !lan_ip.is_empty();
        let gateway = self.d5_gateway.model();
        let peer_online = gateway.peers.iter().any(|peer| peer.online);
        let recent_requests = self.traffic.total.max(self.traffic.rows.len() as u64);
        WizardFacts {
            snapshot_ready,
            lan_ip,
            proxy_port: setup.proxy_port,
            ca_port: setup.ca_port,
            ca_page_url: setup.ca_page_url.clone(),
            ca_available,
            ca_certificate_present: self.d5_setup.copy_ca_certificate().is_some() || ca_available,
            gateway_supported: setup.gateway_supported,
            gateway_runtime_ready: self.runtime_ready,
            gateway_authorized: matches!(
                self.host_service.state(),
                HostServiceState::Installed | HostServiceState::Running
            ),
            gateway_running: gateway.health_label == "running",
            gateway_health: gateway.health_label.clone(),
            peer_count: self.d5_setup.peers().len(),
            peer_config_ready: self.d5_setup.peer_secret_revealed(),
            peer_online,
            test: self.product_test.clone(),
            recent_requests,
            stopped_or_confirmed: self.product_stopped,
        }
    }

    pub fn wizard_view(&self) -> Option<WizardView> {
        self.wizard
            .as_ref()
            .map(|state| build_wizard_view(state, &self.wizard_facts()))
    }

    fn persist_wizard(&mut self) {
        if let Some(wizard) = &self.wizard {
            if let Err(error) = wizard.save(&self.config.data_dir) {
                self.add_toast(ToastKind::Warning, format!("向导进度保存失败：{error}"));
            }
        }
    }

    pub fn select_product_goal(&mut self, goal: UserGoal) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：目标选择已拒绝");
            return false;
        }
        let caps = self.mode_capabilities();
        let decision = select_mode(goal, &caps);
        self.product_goal = Some(goal);
        self.product_mode = decision.mode;
        self.product_mode_reason = decision.reason;
        self.product_mode_overridden = false;
        self.product_test = TestState::NotRun;
        self.product_issue = None;
        self.wizard = Some(load_or_new_wizard(
            &self.config.data_dir,
            goal,
            decision.mode,
        ));
        self.wizard_open = true;
        self.persist_wizard();
        let text = RedactedText::from_trusted_safe(format!(
            "goal selected: {} -> mode {}",
            goal.id(),
            decision.mode.id()
        ));
        self.last_event = text.clone();
        self.diagnostics.push(DiagLevel::Info, text.as_str());
        true
    }

    /// Advanced-settings-only backend override (contract section 1.4/3).
    pub fn override_product_mode(&mut self, mode: AccessMode) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：模式覆盖已拒绝");
            return false;
        }
        self.product_mode = mode;
        self.product_mode_overridden = true;
        self.product_mode_reason = "已在高级设置中手动选择接入方式。";
        self.product_test = TestState::NotRun;
        if let Some(wizard) = self.wizard.as_mut() {
            wizard.mode = mode;
        }
        self.persist_wizard();
        true
    }

    pub fn open_wizard(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：向导弹窗已拒绝");
            return false;
        }
        if self.wizard.is_none() {
            let goal = self.product_goal.unwrap_or(UserGoal::DebugWebRequests);
            self.wizard = Some(load_or_new_wizard(
                &self.config.data_dir,
                goal,
                self.product_mode,
            ));
        }
        self.wizard_open = true;
        if self.connection == ConnectionState::Connected && self.bridge.is_some() {
            let _ = self.request_d5_setup();
            let _ = self.request_d5_gateway_status();
        }
        true
    }

    pub fn close_wizard(&mut self) -> bool {
        if self.wizard_open {
            self.wizard_open = false;
            let text = RedactedText::from_trusted_safe("wizard: closed");
            self.last_event = text.clone();
            self.diagnostics.push(DiagLevel::Info, text.as_str());
            true
        } else {
            false
        }
    }

    pub fn wizard_next(&mut self) -> bool {
        let facts = self.wizard_facts();
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.next(&facts) {
            return false;
        }
        let finished = wizard.finished;
        self.persist_wizard();
        if finished {
            self.add_toast(ToastKind::Success, "接入向导已完成");
        }
        true
    }

    pub fn wizard_back(&mut self) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.back() {
            return false;
        }
        self.persist_wizard();
        true
    }

    pub fn wizard_pause(&mut self) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.pause() {
            return false;
        }
        self.persist_wizard();
        true
    }

    pub fn wizard_resume(&mut self) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.resume() {
            return false;
        }
        self.persist_wizard();
        true
    }

    pub fn wizard_retry(&mut self) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.retry() {
            return false;
        }
        self.product_test = TestState::NotRun;
        self.persist_wizard();
        true
    }

    pub fn wizard_set_device(&mut self, device: DeviceKind) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        if !wizard.set_device(device) {
            return false;
        }
        self.persist_wizard();
        true
    }

    /// Record the user's honest answer to the step-3 test prompt.
    pub fn wizard_answer_test(&mut self, completed: bool) -> bool {
        let Some(wizard) = self.wizard.as_mut() else {
            return false;
        };
        let changed = wizard.answer_test(completed);
        self.persist_wizard();
        changed
    }

    /// Explicit "这一步没看到效果" feedback keeps the step open with guidance.
    pub fn wizard_report_no_effect(&mut self) -> bool {
        if let Some(wizard) = self.wizard.as_mut() {
            if wizard.step == 2 && wizard.answer_test(false) {
                self.product_test = TestState::Failed {
                    reason: "没有看到预期流量",
                };
                self.persist_wizard();
                return true;
            }
        }
        false
    }

    pub fn product_signals(&self) -> ProductSignals {
        let setup = self.d5_setup.model();
        let gateway = self.d5_gateway.model();
        let snapshot_ready =
            matches!(self.snapshot, SnapshotState::Ready(_)) || setup.proxy_port != 0;
        let lan_available = usable_lan_ip(&setup.lan_ip).is_some()
            || match &self.snapshot {
                SnapshotState::Ready(snapshot) => usable_lan_ip(&snapshot.setup.lan_hint).is_some(),
                _ => false,
            };
        let (connected_device_count, device_names) = {
            let rows = self.d5_devices.rows();
            let live: Vec<String> = rows
                .iter()
                .filter(|row| !row.revoked)
                .map(|row| row.display_name.clone())
                .collect();
            if !rows.is_empty() {
                (live.len(), live)
            } else {
                match &self.snapshot {
                    SnapshotState::Ready(snapshot) => {
                        let live: Vec<String> = snapshot
                            .devices
                            .iter()
                            .filter(|device| device.status != "revoked")
                            .map(|device| device.display_name.clone())
                            .collect();
                        (live.len(), live)
                    }
                    _ => (0, Vec::new()),
                }
            }
        };
        let recent_capture_ms = self
            .traffic
            .rows
            .iter()
            .map(|row| row.ts_ms)
            .max()
            .or(self.product_last_capture_ms);
        let health = gateway.health_label.clone();
        let gateway_active = gateway.available && health == "running";
        let gateway_recovering = health == "starting" || health == "stopping";
        let gateway_recovery_failed = gateway.recovery.status == "failed"
            || health == "recovery_failed"
            || self.product_issue == Some(UserIssue::RecoveryFailed);
        let helper_needs_authorization =
            self.host_service.state() == HostServiceState::NeedsAuthorization;
        let last_issue = self
            .product_issue
            .or_else(|| {
                self.last_error
                    .as_ref()
                    .and_then(|error| issue_for_error(error.as_str()))
            })
            .or_else(|| {
                if !self.runtime_ready {
                    Some(UserIssue::RuntimeMissing)
                } else {
                    None
                }
            });
        ProductSignals {
            snapshot_ready,
            bridge_connected: self.connection == ConnectionState::Connected,
            operation_pending: matches!(self.operation, OperationState::Pending { .. }),
            bridge_closed: matches!(
                self.connection,
                ConnectionState::Closing | ConnectionState::Closed
            ) || self.is_closing(),
            service_stopped: self.product_stopped,
            goal: self.product_goal,
            mode: self.product_mode,
            mode_reason: self.product_mode_reason,
            gateway_health: health,
            gateway_active,
            gateway_recovering,
            gateway_recovery_failed,
            helper_needs_authorization,
            runtime_ready: self.runtime_ready,
            lan_available,
            connected_device_count,
            device_names,
            recent_capture_ms,
            now_ms: ui_now_ms(),
            test: self.product_test.clone(),
            last_issue,
        }
    }

    pub fn product_overview(&self) -> ProductOverview {
        product_overview(&self.product_signals())
    }

    /// One primary action per state (contract section 4).
    pub fn product_primary_action(&mut self) -> bool {
        let overview = self.product_overview();
        if !overview.primary_enabled {
            self.record_rejection("当前状态不能执行该操作（正在恢复或服务已关闭）");
            return false;
        }
        match overview.primary_action {
            UserAction::Start | UserAction::Restart => self.start_product_service(),
            UserAction::StopAndRestore => self.stop_product_service(),
            UserAction::Authorize => self.authorize_background_service(),
            UserAction::Repair => self.repair_product_service(),
            UserAction::TestConnection => self.run_connection_test(),
            UserAction::ShowSteps => self.open_wizard(),
            UserAction::CheckAgain => self.request_d5_gateway_status(),
            UserAction::UseHttpProxy => {
                self.product_mode = AccessMode::HttpProxy;
                self.product_mode_overridden = false;
                self.product_mode_reason = "已改用 HTTP 代理。";
                self.open_wizard()
            }
            UserAction::AdvancedDiagnostics => self.navigate_to(NavRoute::Gateway),
            UserAction::Wait => false,
        }
    }

    pub fn product_secondary_action(&mut self) -> bool {
        let overview = self.product_overview();
        match overview.secondary_action {
            Some(UserAction::TestConnection) => self.run_connection_test(),
            Some(UserAction::UseHttpProxy) => {
                self.product_mode = AccessMode::HttpProxy;
                self.product_mode_overridden = false;
                self.product_mode_reason = "已改用 HTTP 代理。";
                self.request_refresh()
            }
            Some(UserAction::CheckAgain) => self.request_d5_gateway_status(),
            Some(UserAction::AdvancedDiagnostics) => self.navigate_to(NavRoute::Gateway),
            _ => false,
        }
    }

    /// Start the chosen access mode. HTTP proxy starts by (re)connecting the
    /// engine runtime; gateway/WireGuard go through the explicit confirmation
    /// before touching host network state.
    pub fn start_product_service(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：开始请求已拒绝");
            return false;
        }
        self.product_stopped = false;
        self.product_issue = None;
        self.product_test = TestState::NotRun;
        if self.connection == ConnectionState::Disconnected {
            let started = self.reconnect();
            return started;
        }
        if self.connection != ConnectionState::Connected {
            self.record_rejection("服务尚未连接，请稍候重试");
            return false;
        }
        match self.product_mode {
            AccessMode::HttpProxy => self.request_refresh(),
            AccessMode::LanGateway => {
                if self.d5_gateway.model().health_label == "running" {
                    self.request_refresh()
                } else {
                    self.open_d5_confirm(crate::d5_models::D5DangerousAction::GatewayStart {
                        transport: TransportId::SingBox,
                    })
                }
            }
            AccessMode::WireGuard => {
                if self.d5_gateway.model().health_label == "running" {
                    self.request_refresh()
                } else {
                    self.open_d5_confirm(crate::d5_models::D5DangerousAction::GatewayStart {
                        transport: TransportId::WireGuard,
                    })
                }
            }
        }
    }

    /// "停止并恢复": ask the real backend to stop listeners/gateway and restore
    /// network state. State becomes Stopped only after the backend's real
    /// Disconnected event; a failure maps to a recovery issue instead.
    pub fn stop_product_service(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：停止请求已拒绝");
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error("停止服务", &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        if self.connection != ConnectionState::Connected {
            self.product_stopped = true;
            return true;
        }
        match bridge.submit(BridgeCommand::StopService) {
            Ok(()) => {
                self.product_stop_pending = true;
                self.product_test = TestState::NotRun;
                self.last_event = RedactedText::from_trusted_safe("stop service requested");
                self.diagnostics
                    .push(DiagLevel::Info, "stop service requested");
                true
            }
            Err(error) => {
                self.product_stop_pending = false;
                self.product_issue = Some(UserIssue::RecoveryFailed);
                self.record_error("停止服务", &error);
                false
            }
        }
    }

    pub fn authorize_background_service(&mut self) -> bool {
        // The system authorization prompt is handled by the host-service layer;
        // open the wizard step that explains and triggers it.
        self.open_wizard()
    }

    pub fn repair_product_service(&mut self) -> bool {
        if !self.mode_capabilities().gateway_runtime_ready {
            self.open_wizard();
            return true;
        }
        self.request_refresh()
    }

    /// Start an identifiable connection test. The user opens the exact URL on
    /// the device being verified; only a captured request with that exact host
    /// and nonce path can pass. Polling tolerates delayed capture and stops at
    /// a fixed deadline.
    pub fn run_connection_test(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：测试连接已拒绝");
            return false;
        }
        if self.connection != ConnectionState::Connected {
            self.product_test = TestState::Failed {
                reason: "服务尚未连接",
            };
            self.add_toast(ToastKind::Warning, "测试连接失败：服务尚未连接");
            return false;
        }
        if self.bridge.is_none() {
            self.product_test = TestState::Failed {
                reason: "测试服务不可用",
            };
            self.add_toast(ToastKind::Warning, "测试连接失败：测试服务不可用");
            return false;
        }
        let target = ConnectionTestTarget::fresh();
        let target_url = target.url.clone();
        let now = Instant::now();
        self.connection_test = Some(PendingConnectionTest {
            target,
            query_request_id: None,
            next_query_at: now,
            deadline: now + CONNECTION_TEST_WINDOW,
            attempts: 0,
        });
        self.product_test = TestState::Running {
            target_url: target_url.clone(),
        };
        self.product_issue = None;
        if let Some(wizard) = self.wizard.as_mut() {
            wizard.test_completed = None;
        }
        let submitted = self.submit_connection_test_query(now);
        self.add_toast(
            ToastKind::Info,
            format!("请在设备上打开测试地址：{target_url}"),
        );
        self.diagnostics
            .push(DiagLevel::Info, "identifiable connection test started");
        submitted
    }

    pub fn connection_test_target(&self) -> Option<&str> {
        self.connection_test
            .as_ref()
            .map(|pending| pending.target.url.as_str())
    }

    #[cfg(test)]
    pub(crate) fn install_connection_test_for_test(
        &mut self,
        target: ConnectionTestTarget,
        now: Instant,
        query_request_id: u64,
    ) {
        self.product_test = TestState::Running {
            target_url: target.url.clone(),
        };
        self.connection_test = Some(PendingConnectionTest {
            target,
            query_request_id: Some(query_request_id),
            next_query_at: now,
            deadline: now + CONNECTION_TEST_WINDOW,
            attempts: 1,
        });
    }

    fn submit_connection_test_query(&mut self, now: Instant) -> bool {
        let Some(pending) = self.connection_test.as_ref() else {
            return false;
        };
        if pending.query_request_id.is_some() || pending.attempts >= 32 {
            return false;
        }
        if self.bridge.is_none() {
            return false;
        }
        let request_id = self.traffic.alloc_request_id();
        let request = crate::traffic::TrafficQueryRequest {
            request_id,
            generation: self.traffic.generation,
            kind: TrafficQueryKind::ManualRefresh,
            filter: TrafficFilter {
                host: pending.target.host.clone(),
                path: pending.target.path.clone(),
                ..TrafficFilter::default()
            },
            limit: CONNECTION_TEST_QUERY_LIMIT,
            cursor: None,
        };
        let submitted = self
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.submit(BridgeCommand::TrafficQuery(request)).is_ok());
        if let Some(pending) = self.connection_test.as_mut() {
            pending.next_query_at = now + CONNECTION_TEST_RETRY;
            if submitted {
                pending.query_request_id = Some(request_id);
                pending.attempts = pending.attempts.saturating_add(1);
            }
        }
        submitted
    }

    /// Called from the UI poll. A live bridge event wakes the UI promptly; the
    /// deadline is still driven here so a missing response can never leave the
    /// UI stuck in "正在测试".
    pub fn advance_connection_test(&mut self) {
        self.advance_connection_test_at(Instant::now());
    }

    pub(crate) fn advance_connection_test_at(&mut self, now: Instant) {
        let Some(pending) = self.connection_test.as_ref() else {
            return;
        };
        if !matches!(self.product_test, TestState::Running { .. }) {
            return;
        }
        if now >= pending.deadline {
            self.fail_connection_test("等待 15 秒后仍未观察到测试地址");
            return;
        }
        if pending.query_request_id.is_none() && now >= pending.next_query_at {
            let _ = self.submit_connection_test_query(now);
        }
    }

    fn handle_connection_test_response(
        &mut self,
        response: &crate::traffic::TrafficQueryResponse,
    ) -> bool {
        let observed = self
            .connection_test
            .as_ref()
            .map(|pending| {
                response
                    .data
                    .as_ref()
                    .map(|data| pending.target.observed_requests(&data.rows))
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        if observed > 0 {
            self.product_test = TestState::Passed {
                observed_requests: observed,
            };
            self.connection_test = None;
            self.add_toast(
                ToastKind::Success,
                format!("测试连接通过：已捕获测试地址 {observed} 次"),
            );
            self.diagnostics.push(
                DiagLevel::Success,
                format!("connection test passed: exact_target_observed={observed}"),
            );
            return true;
        }
        if let Some(pending) = self.connection_test.as_mut() {
            pending.query_request_id = None;
            pending.next_query_at = Instant::now() + CONNECTION_TEST_RETRY;
        }
        self.diagnostics.push(
            DiagLevel::Info,
            format!(
                "connection test poll: exact_target_observed=0 error={}",
                response.error.is_some()
            ),
        );
        true
    }

    fn fail_connection_test(&mut self, reason: &'static str) {
        self.product_test = TestState::Failed { reason };
        self.connection_test = None;
        self.add_toast(
            ToastKind::Warning,
            format!("测试连接失败：{reason}。请确认设备使用 ProxyBot 并重新打开测试地址"),
        );
        self.diagnostics.push(
            DiagLevel::Warning,
            format!("connection test failed: {reason}"),
        );
    }

    pub fn host_service_view(&self) -> HostServiceView {
        self.host_service.view()
    }

    pub(crate) fn in_app_bundle(&self) -> bool {
        std::env::current_exe()
            .ok()
            .is_some_and(|exe| exe.to_string_lossy().contains(".app/Contents/MacOS/"))
    }

    fn host_service_paths(&self) -> HelperPaths {
        let bundle = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                exe.parent()
                    .and_then(std::path::Path::parent)
                    .and_then(std::path::Path::parent)
                    .map(std::path::Path::to_path_buf)
            })
            .unwrap_or_else(|| std::path::PathBuf::from("/Applications/ProxyBot.app"));
        HelperPaths::for_app_bundle(bundle)
    }

    fn host_service_ports(&self) -> HostServicePorts {
        HostServicePorts::new(HELPER_TRANSPARENT_PORT)
    }

    /// Probe the real SMAppService registration, launchd job and helper socket
    /// and apply the verified state. Outside a `.app` bundle this is skipped
    /// (no Objective-C system call without a bundle).
    pub fn refresh_host_service(&mut self) {
        if !self.in_app_bundle() {
            return;
        }
        let bundled = default_bundled_versions();
        let paths = self.host_service_paths();
        let ports = self.host_service_ports();
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
        let outcome = probe_host_service_detailed(&host, &paths, &bundled, ports);
        let _ = self.host_service.apply_detailed_probe(outcome);
    }

    fn record_host_service_outcome(&mut self, context: &str, outcome: &ServiceOperationOutcome) {
        match outcome {
            ServiceOperationOutcome::Completed { .. } => {
                self.add_toast(ToastKind::Info, "后台服务操作已完成");
                self.diagnostics.push(
                    DiagLevel::Info,
                    format!("host service {context} completed and verified"),
                );
            }
            ServiceOperationOutcome::NeedsAuthorization { detail } => {
                self.add_toast(
                    ToastKind::Warning,
                    "请在系统设置中允许 ProxyBot 的后台服务，然后重试",
                );
                self.diagnostics.push(
                    DiagLevel::Warning,
                    format!("host service {context} needs authorization: {detail}"),
                );
            }
            ServiceOperationOutcome::AuthorizationDenied => {
                self.add_toast(
                    ToastKind::Warning,
                    "系统授权已取消或拒绝，后台服务未完成设置",
                );
                self.diagnostics.push(
                    DiagLevel::Warning,
                    format!("host service {context} authorization denied"),
                );
            }
            ServiceOperationOutcome::Failed { step, detail, .. } => {
                self.add_toast(ToastKind::Warning, "后台服务操作失败，请查看高级诊断");
                self.diagnostics.push(
                    DiagLevel::Error,
                    format!("host service {context} failed at {step}: {detail}"),
                );
            }
            ServiceOperationOutcome::Blocked { detail } => {
                self.add_toast(ToastKind::Warning, "当前环境无法完成后台服务操作");
                self.diagnostics.push(
                    DiagLevel::Warning,
                    format!("host service {context} blocked: {detail}"),
                );
            }
        }
        self.last_event =
            RedactedText::from_trusted_safe(format!("host service {context} finished"));
    }

    fn run_host_install(&mut self) {
        if !self.in_app_bundle() {
            let _ = self
                .host_service
                .apply(HostServiceEvent::AuthorizationCompleted { granted: false });
            self.add_toast(
                ToastKind::Warning,
                "当前不是完整应用包，无法准备后台服务；请修复安装",
            );
            return;
        }
        let bundled = default_bundled_versions();
        let paths = self.host_service_paths();
        let ports = self.host_service_ports();
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
        let outcome = HostServiceExecutor::new(&host).install(&paths, &bundled, ports);
        self.record_host_service_outcome("install", &outcome);
        self.refresh_host_service();
    }

    fn run_host_upgrade(&mut self) {
        if !self.in_app_bundle() {
            let _ = self.host_service.apply(HostServiceEvent::ProbeFailed {
                detail: "not running from an app bundle; cannot upgrade background service".into(),
            });
            self.add_toast(
                ToastKind::Warning,
                "当前不是完整应用包，无法更新后台服务；请修复安装",
            );
            return;
        }
        let bundled = default_bundled_versions();
        let paths = self.host_service_paths();
        let ports = self.host_service_ports();
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
        let outcome = HostServiceExecutor::new(&host).upgrade(&paths, &bundled, ports);
        self.record_host_service_outcome("upgrade", &outcome);
        self.refresh_host_service();
    }

    fn run_host_stop_and_restore(&mut self) {
        if !self.in_app_bundle() {
            let _ = self.stop_product_service();
            return;
        }
        let bundled = default_bundled_versions();
        let paths = self.host_service_paths();
        let ports = self.host_service_ports();
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
        let outcome = HostServiceExecutor::new(&host).stop_idempotent(&paths, &bundled, ports);
        match &outcome {
            ServiceOperationOutcome::Completed { facts, .. } => {
                let _ = self.host_service.apply(HostServiceEvent::StopCompleted {
                    residual: facts.residual.clone(),
                });
            }
            ServiceOperationOutcome::Failed {
                step,
                detail,
                residual,
            } if *step == "cleanup-network" || *step == "verify-stop" => {
                let _ = self.host_service.apply(HostServiceEvent::StopCompleted {
                    residual: residual.clone(),
                });
                let _ = detail;
            }
            ServiceOperationOutcome::Failed { detail, .. } => {
                let _ = self.host_service.apply(HostServiceEvent::ProbeFailed {
                    detail: detail.clone(),
                });
            }
            _ => {}
        }
        self.record_host_service_outcome("stop", &outcome);
        let _ = self.stop_product_service();
        self.refresh_host_service();
    }

    fn run_host_recovery(&mut self, trigger: RecoveryTrigger) {
        if !self.in_app_bundle() {
            return;
        }
        let bundled = default_bundled_versions();
        let paths = self.host_service_paths();
        let ports = self.host_service_ports();
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
        let outcome = HostServiceExecutor::new(&host).recover(trigger, &paths, &bundled, ports);
        match outcome {
            crate::host_service::RecoveryOutcome::Recovered {
                facts,
                registration,
                ..
            } => {
                let _ = self
                    .host_service
                    .apply(HostServiceEvent::ProbeWithRegistration {
                        facts,
                        registration,
                    });
            }
            crate::host_service::RecoveryOutcome::NeedsAuthorization { detail, report } => {
                let _ = self
                    .host_service
                    .apply_detailed_probe(DetailedProbeOutcome::Observed(report));
                self.diagnostics.push(
                    DiagLevel::Warning,
                    format!("host recovery needs authorization: {detail}"),
                );
            }
            crate::host_service::RecoveryOutcome::Observed { report } => {
                let _ = self
                    .host_service
                    .apply_detailed_probe(DetailedProbeOutcome::Observed(report));
            }
            crate::host_service::RecoveryOutcome::Failed { step, detail, .. } => {
                let _ = self.host_service.apply(HostServiceEvent::ProbeFailed {
                    detail: detail.clone(),
                });
                self.diagnostics.push(
                    DiagLevel::Error,
                    format!("host recovery failed at {step}: {detail}"),
                );
            }
        }
    }

    /// Map a host-service UI action onto the product flows. Real system
    /// authorization/install is only considered if the platform bridge
    /// confirms it; without it the state stays honest (no fake success).
    pub fn host_service_ui_action(&mut self, action: HostUiAction) -> bool {
        match action {
            HostUiAction::None => false,
            HostUiAction::Start => {
                if matches!(
                    self.host_service.state(),
                    HostServiceState::Installed | HostServiceState::Uninstalled
                ) && self.in_app_bundle()
                {
                    let _ = self.host_service.apply(HostServiceEvent::StartRequested);
                    let bundled = default_bundled_versions();
                    let host = RealHostSystem::with_bundled(&self.config.data_dir, &bundled);
                    match host.request_start_gateway() {
                        Ok(()) => {
                            let _ = self
                                .host_service
                                .apply(HostServiceEvent::GatewayStartedVerified);
                            self.refresh_host_service();
                        }
                        Err(detail) => {
                            let _ = self.host_service.apply(HostServiceEvent::ProbeFailed {
                                detail: detail.clone(),
                            });
                            self.add_toast(
                                ToastKind::Warning,
                                "无法启动局域网透明网关，请查看高级诊断",
                            );
                            self.diagnostics.push(
                                DiagLevel::Error,
                                format!("host service start failed: {detail}"),
                            );
                        }
                    }
                    true
                } else {
                    self.start_product_service()
                }
            }
            HostUiAction::Authorize => {
                let _ = self
                    .host_service
                    .apply(HostServiceEvent::AuthorizationRequested);
                self.run_host_install();
                true
            }
            HostUiAction::StopAndRestore => {
                let _ = self.host_service.apply(HostServiceEvent::StopRequested);
                self.run_host_stop_and_restore();
                true
            }
            HostUiAction::Repair => {
                let action = self
                    .host_service
                    .apply(HostServiceEvent::RepairRequested)
                    .action;
                match action {
                    HostServiceAction::UpgradeService => self.run_host_upgrade(),
                    HostServiceAction::RepairService => self.run_host_install(),
                    _ => {
                        let _ = self.repair_product_service();
                    }
                }
                true
            }
            HostUiAction::Upgrade => {
                let _ = self.host_service.apply(HostServiceEvent::UpgradeRequested);
                self.run_host_upgrade();
                true
            }
            HostUiAction::Retry => self.request_refresh(),
            HostUiAction::OpenSettings => self.navigate_to(NavRoute::Setup),
            HostUiAction::SwitchToHttpProxy => {
                self.product_mode = AccessMode::HttpProxy;
                self.product_mode_overridden = false;
                self.product_mode_reason = "已改用 HTTP 代理。";
                self.open_wizard()
            }
            HostUiAction::TestConnection => self.run_connection_test(),
            HostUiAction::ShowDetails => self.navigate_to(NavRoute::Gateway),
        }
    }

    /// Apply a host-service lifecycle event (sleep/wake/network change/crash/
    /// upgrade) to the pure state machine; real system effects are wired by
    /// the host-service executor on macOS and reported honestly when blocked.
    pub fn apply_host_service_event(&mut self, event: HostServiceEvent) -> HostServiceAction {
        let trigger = match &event {
            HostServiceEvent::SystemWake => Some(RecoveryTrigger::SystemWake),
            HostServiceEvent::NetworkChanged(change) => {
                Some(RecoveryTrigger::NetworkChanged(*change))
            }
            HostServiceEvent::HelperCrashed => Some(RecoveryTrigger::HelperCrashed),
            HostServiceEvent::UncleanShutdownDetected => Some(RecoveryTrigger::UncleanShutdown),
            _ => None,
        };
        let app_exiting = matches!(event, HostServiceEvent::AppExiting);
        let action = self.host_service.apply(event).action;
        if app_exiting && action == HostServiceAction::StopGatewayAndCleanup {
            self.run_host_stop_and_restore();
        }
        if let Some(trigger) = trigger {
            #[cfg(test)]
            self.recovery_dispatch_log.push(trigger);
            self.run_host_recovery(trigger);
        }
        action
    }

    /// Install an injectable recovery event source. Production installs the
    /// platform source from `lifecycle::setup`; tests inject a fake channel.
    pub(crate) fn set_recovery_event_source(&mut self, source: Box<dyn HostRecoveryEventSource>) {
        self.recovery_events = Some(HostRecoveryRuntime::new(
            source,
            HostRecoveryCoordinator::DEFAULT_DEBOUNCE,
        ));
    }

    /// Production startup: install the platform macOS observer source. Only
    /// called from `lifecycle::setup` inside a real app bundle and outside
    /// tests, so unit tests never touch NSWorkspace/SMAppService.
    #[cfg(not(test))]
    pub(crate) fn install_platform_recovery_events(&mut self) {
        if self.recovery_events.is_some() {
            return;
        }
        let host = RealHostSystem::with_bundled(&self.config.data_dir, &default_bundled_versions());
        self.set_recovery_event_source(Box::new(
            crate::macos_events::PlatformHostRecoverySource::start(host),
        ));
    }

    pub(crate) fn has_recovery_event_source(&self) -> bool {
        self.recovery_events.is_some()
    }

    /// UI-thread poll: drain raw source events into the debounce/merge
    /// coordinator and dispatch at most one merged event through
    /// `apply_host_service_event` (the fail-closed recovery path).
    pub(crate) fn poll_host_recovery_events(&mut self) -> bool {
        self.poll_host_recovery_events_at(Instant::now())
    }

    pub(crate) fn poll_host_recovery_events_at(&mut self, now: Instant) -> bool {
        let Some(runtime) = self.recovery_events.as_mut() else {
            return false;
        };
        let raw = runtime.source.drain_events();
        if !raw.is_empty() {
            runtime.coordinator.ingest_all(raw, now);
        }
        let Some(event) = runtime.coordinator.take_due(now) else {
            return false;
        };
        let changed = self.dispatch_host_recovery_event(event);
        if let Some(runtime) = self.recovery_events.as_mut() {
            runtime.coordinator.finish();
        }
        changed
    }

    fn dispatch_host_recovery_event(&mut self, event: HostRecoveryEvent) -> bool {
        self.diagnostics.push(
            DiagLevel::Info,
            format!("host recovery event observed: {}", event.label()),
        );
        match event.host_service_event() {
            Some(host_event) => {
                let _ = self.apply_host_service_event(host_event);
            }
            None => {
                // Re-registration is verified through the real probe; never
                // synthesize a success event from the observation alone.
                #[cfg(test)]
                {
                    self.recovery_refresh_count = self.recovery_refresh_count.saturating_add(1);
                }
                self.refresh_host_service();
                self.last_event = RedactedText::from_trusted_safe("helper registration refreshed");
            }
        }
        true
    }

    pub fn product_test_label_is_passed(&self) -> bool {
        matches!(self.product_test, TestState::Passed { .. })
    }

    /// Rule transport currently selected by the product mode.
    pub fn rule_transport(&self) -> RuleTransport {
        match self.product_mode {
            AccessMode::HttpProxy => RuleTransport::HttpProxy,
            AccessMode::LanGateway => RuleTransport::GatewaySingBox,
            AccessMode::WireGuard => RuleTransport::GatewayWireGuard,
        }
    }

    /// User-facing rule presets derived from the real engine catalog. Only
    /// presets backed by real policy are toggleable; fixed/unsupported presets
    /// carry an explicit reason instead of a fake toggle.
    pub fn rule_preset_views(&self) -> Vec<RulePresetView> {
        self.rules_presets
            .catalog(self.rule_transport())
            .into_iter()
            .map(|preset| {
                let id = preset.id.as_str().to_string();
                // Device scope uses the dedicated device picker below rather
                // than the generic boolean toggle.
                let dedicated_picker = id == "device_scope";
                RulePresetView {
                    id,
                    name: preset.name,
                    description: preset.description,
                    scope: preset.scope,
                    limits: preset.limitation,
                    supported: preset.supported,
                    toggleable: preset.toggleable && !dedicated_picker,
                    enabled: matches!(preset.state, PresetState::On | PresetState::FixedOn),
                    state_label: preset.current,
                    unavailable_reason: preset.reason.unwrap_or_default(),
                }
            })
            .collect()
    }

    fn gateway_device_targets(&self) -> Vec<DeviceTarget> {
        self.d5_devices
            .rows()
            .iter()
            .filter(|row| {
                row.registered
                    && !row.revoked
                    && row.transport == Some(DeviceTransport::SingBox)
                    && row
                        .source_ip
                        .as_deref()
                        .and_then(|value| value.parse::<std::net::Ipv4Addr>().ok())
                        .is_some_and(|ip| {
                            !ip.is_unspecified() && !ip.is_loopback() && !ip.is_multicast()
                        })
            })
            .filter_map(|row| {
                row.source_ip
                    .as_ref()
                    .map(|ip| DeviceTarget::new(row.id.clone(), ip.clone()))
            })
            .collect()
    }

    pub fn device_scope_options(&self) -> Vec<DeviceScopeOptionView> {
        if self.rule_transport() != RuleTransport::GatewaySingBox {
            return Vec::new();
        }
        let selected = match &self.rules_presets.device_scope {
            DeviceScope::All => &[][..],
            DeviceScope::Selected { device_ids } => device_ids.as_slice(),
        };
        self.gateway_device_targets()
            .into_iter()
            .filter_map(|target| {
                let row = self
                    .d5_devices
                    .rows()
                    .iter()
                    .find(|row| row.id == target.device_id)?;
                Some(DeviceScopeOptionView {
                    selected: selected.iter().any(|id| id == &target.device_id),
                    id: target.device_id,
                    label: row.display_name.clone(),
                    source_ip: target.source_ip,
                })
            })
            .collect()
    }

    fn commit_device_scope(&mut self, candidate: RulesPresets) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：设备范围修改已拒绝");
            return false;
        }
        let previous = self.rules_presets.clone();
        let path = gateway_devices_path(&self.config.data_dir);
        let targets = self.gateway_device_targets();
        if let Err(error) =
            candidate.write_gateway_devices_file(RuleTransport::GatewaySingBox, &targets, &path)
        {
            self.rules_presets_error = Some(format!("设备范围无法生效：{error}"));
            self.add_toast(ToastKind::Warning, "设备范围未修改：所选设备地址不可用");
            return false;
        }
        if let Err(error) = candidate.save(&self.config.data_dir) {
            let _ =
                previous.write_gateway_devices_file(RuleTransport::GatewaySingBox, &targets, &path);
            self.rules_presets_error = Some(format!("规则配置保存失败：{error}"));
            self.record_rejection("规则配置保存失败");
            return false;
        }
        self.rules_presets = candidate;
        self.rules_presets_error = None;
        let _ = self.request_refresh();
        self.add_toast(
            ToastKind::Info,
            "设备范围已保存；开始或重启局域网网关后生效",
        );
        true
    }

    pub fn select_all_gateway_devices(&mut self) -> bool {
        let mut candidate = self.rules_presets.clone();
        candidate.device_scope = DeviceScope::All;
        self.commit_device_scope(candidate)
    }

    pub fn toggle_gateway_device_scope(&mut self, device_id: &str) -> bool {
        if !self
            .gateway_device_targets()
            .iter()
            .any(|target| target.device_id == device_id)
        {
            self.record_rejection("该设备没有可用于透明网关的地址");
            return false;
        }
        let mut candidate = self.rules_presets.clone();
        let mut ids = match &candidate.device_scope {
            DeviceScope::All => Vec::new(),
            DeviceScope::Selected { device_ids } => device_ids.clone(),
        };
        if let Some(index) = ids.iter().position(|id| id == device_id) {
            ids.remove(index);
        } else {
            ids.push(device_id.to_string());
        }
        candidate.device_scope = if ids.is_empty() {
            DeviceScope::All
        } else {
            DeviceScope::Selected { device_ids: ids }
        };
        self.commit_device_scope(candidate)
    }

    pub fn toggle_rule_preset(&mut self, id: &str) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：规则修改已拒绝");
            return false;
        }
        let changed = match id {
            "block_quic" => {
                if self.rule_transport() != RuleTransport::GatewaySingBox {
                    self.record_rejection("当前接入方式不支持切换阻断 QUIC");
                    return false;
                }
                self.rules_presets.block_quic = !self.rules_presets.block_quic;
                true
            }
            "content_mode" => {
                self.rules_presets.content_mode = match self.rules_presets.content_mode {
                    ContentMode::SaveContent => ContentMode::MetadataOnly,
                    ContentMode::MetadataOnly => ContentMode::SaveContent,
                };
                true
            }
            _ => false,
        };
        if !changed {
            self.record_rejection("当前运行时未提供该规则开关，无法启用");
            return false;
        }
        if let Err(error) = self.rules_presets.save(&self.config.data_dir) {
            self.rules_presets_error = Some(format!("规则配置保存失败：{error}"));
            self.record_rejection("规则配置保存失败");
            return false;
        }
        self.rules_presets_error = None;
        if id == "content_mode" && self.operation.pending_kind().is_none() {
            let _ = self.request_refresh();
        }
        let text = RedactedText::from_trusted_safe(format!("rule preset toggled: {id}"));
        self.last_event = text.clone();
        self.diagnostics.push(DiagLevel::Info, text.as_str());
        self.add_toast(
            ToastKind::Info,
            "规则已更新；网关相关规则将在下次开始连接时生效",
        );
        true
    }

    /// Drop one-time peer config/QR and CA display data on navigation,
    /// disconnect, shutdown or exit. PeerDelivery zeroizes on drop.
    pub fn clear_d5_sensitive(&mut self) {
        self.d5_setup.clear_peer_delivery();
        self.d5_setup.clear_ca_certificate();
    }

    /// Open the in-app getting-started guide. While connected, also request a
    /// fresh Setup/Gateway query so the guide reads current real ports/state.
    pub fn open_guide(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：接入向导已拒绝");
            return false;
        }
        if self.wizard.is_none() {
            let goal = self.product_goal.unwrap_or(UserGoal::DebugWebRequests);
            self.wizard = Some(load_or_new_wizard(
                &self.config.data_dir,
                goal,
                self.product_mode,
            ));
        }
        self.guide_open = true;
        self.wizard_open = true;
        let event = RedactedText::from_trusted_safe("guide: opened");
        self.last_event = event.clone();
        self.diagnostics.push(DiagLevel::Info, event.as_str());
        if self.connection == ConnectionState::Connected && self.bridge.is_some() {
            let _ = self.request_d5_setup();
            let _ = self.request_d5_gateway_status();
        }
        true
    }

    pub fn close_guide(&mut self) -> bool {
        if self.guide_open {
            self.guide_open = false;
            self.wizard_open = false;
            let event = RedactedText::from_trusted_safe("guide: closed");
            self.last_event = event.clone();
            self.diagnostics.push(DiagLevel::Info, event.as_str());
            true
        } else {
            false
        }
    }

    pub fn toggle_guide(&mut self) -> bool {
        if self.guide_open {
            self.close_guide()
        } else {
            self.open_guide()
        }
    }

    pub fn dismiss_guide_prompt(&mut self) -> bool {
        if !self.guide_prompt_dismissed {
            self.guide_prompt_dismissed = true;
            let event = RedactedText::from_trusted_safe("guide: prompt dismissed");
            self.last_event = event.clone();
            self.diagnostics.push(DiagLevel::Info, event.as_str());
            true
        } else {
            false
        }
    }

    /// First-open prompt is shown on Home/Activity until explicitly dismissed.
    pub fn guide_prompt_visible(&self) -> bool {
        !self.guide_prompt_dismissed && !self.guide_open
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
            ConfirmAction::D5(action) => self.confirm_d5_action(action),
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

    fn record_d5_error(&mut self, context: &str, message: &str) {
        let text = RedactedText::new(format!("{context}：{message}"));
        self.last_error = Some(text.clone());
        self.last_event = text.clone();
        self.add_toast(ToastKind::Error, text.as_str());
        self.diagnostics.push(DiagLevel::Error, text.as_str());
    }

    fn submit_d5_command(&mut self, command: BridgeCommand, context: &str) -> bool {
        if self.is_closing() {
            self.record_rejection(format!("关闭中：{context}已拒绝"));
            return false;
        }
        if self.connection != ConnectionState::Connected {
            self.record_rejection(format!(
                "当前未连接（{}），{context}已拒绝",
                self.connection.label()
            ));
            return false;
        }
        let Some(bridge) = &self.bridge else {
            self.record_error(context, &BridgeSubmitError::BackendUnavailable);
            return false;
        };
        match bridge.submit(command) {
            Ok(()) => {
                self.last_rejection = None;
                self.last_event = RedactedText::from_trusted_safe(format!("{context} submitted"));
                true
            }
            Err(error) => {
                self.record_error(context, &error);
                false
            }
        }
    }

    pub fn request_d5_devices(&mut self) -> bool {
        self.submit_d5_command(BridgeCommand::D5Device(D5DeviceRequest::List), "加载设备")
    }

    pub fn request_d5_device_detail(&mut self, device_id: &str) -> bool {
        self.submit_d5_command(
            BridgeCommand::D5Device(D5DeviceRequest::Detail {
                device_id: device_id.into(),
            }),
            "加载设备详情",
        )
    }

    pub fn request_d5_gateway_status(&mut self) -> bool {
        self.submit_d5_command(BridgeCommand::D5GatewayStatus, "刷新 Gateway 状态")
    }

    pub fn request_d5_gateway_doctor(&mut self, transport: TransportId) -> bool {
        let context = match transport {
            TransportId::SingBox => "刷新 Wi‑Fi-only SingBox doctor",
            TransportId::WireGuard => "刷新高级 WireGuard doctor",
        };
        self.submit_d5_command(BridgeCommand::D5GatewayDoctor(transport), context)
    }

    pub fn request_d5_gateway_refresh(&mut self) -> bool {
        let status = self.request_d5_gateway_status();
        let singbox = self.request_d5_gateway_doctor(TransportId::SingBox);
        let wireguard = self.request_d5_gateway_doctor(TransportId::WireGuard);
        status || singbox || wireguard
    }

    pub fn request_d5_setup(&mut self) -> bool {
        self.submit_d5_command(BridgeCommand::D5Setup, "加载 Setup/CA/Peer")
    }

    fn load_d5_for_route(&mut self, route: NavRoute) {
        if self.connection != ConnectionState::Connected || self.bridge.is_none() {
            return;
        }
        match route {
            NavRoute::Devices => {
                let _ = self.request_d5_devices();
            }
            NavRoute::Gateway => {
                let _ = self.request_d5_gateway_status();
                let _ = self.request_d5_gateway_doctor(TransportId::SingBox);
                let _ = self.request_d5_gateway_doctor(TransportId::WireGuard);
            }
            NavRoute::Setup => {
                let _ = self.request_d5_setup();
            }
            NavRoute::Home | NavRoute::Rules => {
                let _ = self.request_d5_setup();
                let _ = self.request_d5_gateway_status();
            }
            NavRoute::Traffic => {}
        }
    }

    pub fn set_d5_device_filter(&mut self, filter: DeviceFilter) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：设备筛选已拒绝");
            return false;
        }
        self.d5_devices.set_filter(filter);
        true
    }

    pub fn select_d5_device(&mut self, device_id: &str) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：设备详情已拒绝");
            return false;
        }
        if !self.d5_devices.select(device_id) {
            self.record_rejection("设备不存在或尚未加载");
            return false;
        }
        let detail = self.d5_devices.detail().cloned();
        if let Some(detail) = detail {
            self.d5_device_rename = TextEdit::new(detail.display_name.as_str());
            self.d5_device_notes = TextEdit::new(detail.notes.as_str());
        }
        let _ = self.request_d5_device_detail(device_id);
        true
    }

    pub fn request_d5_device_rename(&mut self) -> bool {
        let Some(device_id) = self
            .d5_devices
            .detail()
            .map(|detail| detail.device_id.clone())
        else {
            self.record_rejection("请选择设备后再重命名/编辑备注");
            return false;
        };
        let prepared = self.d5_devices.prepare_rename(
            &device_id,
            &self.d5_device_rename.text,
            Some(self.d5_device_notes.text.as_str()),
        );
        match prepared {
            Ok(command) => self.submit_d5_command(
                BridgeCommand::D5Device(D5DeviceRequest::Execute(command)),
                "保存设备名称/备注",
            ),
            Err(error) => {
                let message = RedactedText::new(error.to_string());
                self.d5_devices.apply_error(message.as_str());
                self.record_d5_error("保存设备名称/备注", error.to_string().as_str());
                false
            }
        }
    }

    pub fn open_d5_confirm(&mut self, action: D5DangerousAction) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：危险操作已拒绝");
            return false;
        }
        if self.connection != ConnectionState::Connected {
            self.record_rejection(format!(
                "当前未连接（{}），无法打开确认",
                self.connection.label()
            ));
            return false;
        }
        self.dialog = Some(ConfirmDialog::new(ConfirmAction::D5(action)));
        true
    }

    fn confirm_d5_action(&mut self, action: D5DangerousAction) -> bool {
        match action {
            D5DangerousAction::RevokeDevice { ref device_id } => {
                let device_id = device_id.clone();
                self.d5_devices.request_confirmation(action.clone());
                let _ = self.d5_devices.confirm_confirmation();
                match self.d5_devices.revoke_device(&device_id) {
                    Ok(command) => self.submit_d5_command(
                        BridgeCommand::D5Device(D5DeviceRequest::Execute(command)),
                        "撤销设备",
                    ),
                    Err(error) => {
                        let message = RedactedText::new(error.to_string());
                        self.d5_devices.apply_error(message.as_str());
                        self.record_d5_error("撤销设备", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::DeleteDevice { ref device_id } => {
                let device_id = device_id.clone();
                self.d5_devices.request_confirmation(action.clone());
                let _ = self.d5_devices.confirm_confirmation();
                match self.d5_devices.delete_device(&device_id) {
                    Ok(command) => self.submit_d5_command(
                        BridgeCommand::D5Device(D5DeviceRequest::Execute(command)),
                        "删除设备",
                    ),
                    Err(error) => {
                        let message = RedactedText::new(error.to_string());
                        self.d5_devices.apply_error(message.as_str());
                        self.record_d5_error("删除设备", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::GatewayStart { transport } => {
                self.d5_gateway.request_confirmation(action.clone());
                let _ = self.d5_gateway.confirm_confirmation();
                match self.d5_gateway.start_request(transport) {
                    Ok(request) => self.submit_d5_command(
                        BridgeCommand::D5GatewayControl(request),
                        "Gateway 启动",
                    ),
                    Err(error) => {
                        self.record_d5_error("Gateway 启动", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::GatewayStop { transport } => {
                self.d5_gateway.request_confirmation(action.clone());
                let _ = self.d5_gateway.confirm_confirmation();
                match self.d5_gateway.stop_request(transport) {
                    Ok(request) => self.submit_d5_command(
                        BridgeCommand::D5GatewayControl(request),
                        "Gateway 停止",
                    ),
                    Err(error) => {
                        self.record_d5_error("Gateway 停止", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::AddPeer { ref name } => {
                let name = name.clone();
                self.d5_setup.request_confirmation(action.clone());
                let _ = self.d5_setup.confirm_confirmation();
                match self.d5_setup.add_peer_command(&name) {
                    Ok(command) => self.submit_d5_peer_admin(command),
                    Err(error) => {
                        self.record_d5_error("添加 WireGuard peer", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::RevokePeer { ref peer_id } => {
                let peer_id = peer_id.clone();
                self.d5_setup.request_confirmation(action.clone());
                let _ = self.d5_setup.confirm_confirmation();
                match self.d5_setup.revoke_peer_command(&peer_id) {
                    Ok(command) => self.submit_d5_peer_admin(command),
                    Err(error) => {
                        self.record_d5_error("撤销 WireGuard peer", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::ReissuePeer { ref peer_id } => {
                let peer_id = peer_id.clone();
                self.d5_setup.request_confirmation(action.clone());
                let _ = self.d5_setup.confirm_confirmation();
                match self.d5_setup.reissue_peer_command(&peer_id) {
                    Ok(command) => self.submit_d5_peer_admin(command),
                    Err(error) => {
                        self.record_d5_error("重发 WireGuard peer", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::RotatePeerKey { ref peer_id } => {
                let peer_id = peer_id.clone();
                self.d5_setup.request_confirmation(action.clone());
                let _ = self.d5_setup.confirm_confirmation();
                match self.d5_setup.rotate_peer_key_command(&peer_id) {
                    Ok(command) => self.submit_d5_peer_admin(command),
                    Err(error) => {
                        self.record_d5_error("轮换 WireGuard peer key", error.to_string().as_str());
                        false
                    }
                }
            }
            D5DangerousAction::RotateServer => {
                self.d5_setup.request_confirmation(action.clone());
                let _ = self.d5_setup.confirm_confirmation();
                match self.d5_setup.rotate_server_command() {
                    Ok(command) => self.submit_d5_peer_admin(command),
                    Err(error) => {
                        self.record_d5_error(
                            "轮换 WireGuard server key",
                            error.to_string().as_str(),
                        );
                        false
                    }
                }
            }
        }
    }

    fn submit_d5_peer_admin(&mut self, command: proxybot_engine::PeerAdminCommand) -> bool {
        self.submit_d5_command(
            BridgeCommand::D5PeerAdmin {
                command,
                confirmed: true,
            },
            "WireGuard peer 管理",
        )
    }

    pub fn d5_peer_add(&mut self, name: &str) -> bool {
        let action = D5DangerousAction::AddPeer {
            name: name.trim().to_string(),
        };
        if name.trim().is_empty() {
            self.record_rejection("peer 名称不能为空");
            return false;
        }
        self.open_d5_confirm(action)
    }

    pub fn d5_peer_revoke(&mut self, peer_id: &str) -> bool {
        self.open_d5_confirm(D5DangerousAction::RevokePeer {
            peer_id: peer_id.into(),
        })
    }

    pub fn d5_peer_reissue(&mut self, peer_id: &str) -> bool {
        self.open_d5_confirm(D5DangerousAction::ReissuePeer {
            peer_id: peer_id.into(),
        })
    }

    pub fn d5_peer_rotate_key(&mut self, peer_id: &str) -> bool {
        self.open_d5_confirm(D5DangerousAction::RotatePeerKey {
            peer_id: peer_id.into(),
        })
    }

    pub fn d5_peer_rotate_server(&mut self) -> bool {
        self.open_d5_confirm(D5DangerousAction::RotateServer)
    }

    pub fn d5_show_peer_config(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：peer 配置显示已拒绝");
            return false;
        }
        let shown = self.d5_setup.show_peer_config().is_some();
        if shown {
            self.last_event =
                RedactedText::from_trusted_safe("peer config explicitly revealed (one-time)");
            self.add_toast(
                ToastKind::Warning,
                "一次性 peer 配置已显示；离开页面或清理将丢弃",
            );
        }
        shown
    }

    pub fn d5_copy_peer_config_to(&mut self, tx: &mut rune::Tx) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：peer 配置复制已拒绝");
            return false;
        }
        let Some(config) = self.d5_setup.copy_peer_config() else {
            self.record_rejection("请先显式显示一次性 peer 配置");
            return false;
        };
        let bytes = config.len();
        tx.copy(config.to_string());
        self.d5_peer_copy_count = self.d5_peer_copy_count.saturating_add(1);
        self.last_event =
            RedactedText::from_trusted_safe(format!("one-time peer config copied ({bytes} bytes)"));
        self.add_toast(ToastKind::Info, "一次性 peer 配置已复制");
        true
    }

    pub fn d5_show_peer_qr(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：peer QR 显示已拒绝");
            return false;
        }
        let shown = self.d5_setup.show_peer_qr().is_some();
        if shown {
            self.last_event =
                RedactedText::from_trusted_safe("peer QR explicitly revealed (one-time)");
            self.add_toast(
                ToastKind::Warning,
                "一次性 peer QR 已显示；离开页面或清理将丢弃",
            );
        }
        shown
    }

    pub fn d5_copy_peer_qr_to(&mut self, tx: &mut rune::Tx) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：peer QR 复制已拒绝");
            return false;
        }
        let Some(qr) = self.d5_setup.copy_peer_qr() else {
            self.record_rejection("请先显式显示一次性 peer QR");
            return false;
        };
        let bytes = qr.len();
        tx.copy(qr.to_string());
        self.d5_peer_copy_count = self.d5_peer_copy_count.saturating_add(1);
        self.last_event =
            RedactedText::from_trusted_safe(format!("one-time peer QR copied ({bytes} bytes)"));
        self.add_toast(ToastKind::Info, "一次性 peer QR 已复制");
        true
    }

    pub fn d5_clear_peer_delivery(&mut self) -> bool {
        let had = self.d5_setup.clear_peer_delivery();
        if had {
            self.last_event =
                RedactedText::from_trusted_safe("one-time peer delivery cleared/zeroized");
            self.add_toast(ToastKind::Info, "一次性 peer 配置/QR 已清理");
        }
        had
    }

    pub fn d5_show_ca_certificate(&mut self) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：CA 显示已拒绝");
            return false;
        }
        let shown = self.d5_setup.show_ca_certificate().is_some();
        if shown {
            self.last_event = RedactedText::from_trusted_safe("CA certificate explicitly shown");
        }
        shown
    }

    pub fn d5_copy_ca_to(&mut self, tx: &mut rune::Tx) -> bool {
        if self.is_closing() {
            self.record_rejection("关闭中：CA 复制已拒绝");
            return false;
        }
        let Some(pem) = self.d5_setup.copy_ca_certificate() else {
            self.record_rejection("请先显式显示 CA 证书");
            return false;
        };
        tx.copy(pem.to_string());
        self.last_event = RedactedText::from_trusted_safe("CA certificate copied");
        self.add_toast(ToastKind::Info, "CA 证书已复制");
        true
    }

    pub fn d5_clear_ca_certificate(&mut self) -> bool {
        let had = self.d5_setup.clear_ca_certificate();
        if had {
            self.last_event = RedactedText::from_trusted_safe("CA certificate cleared");
        }
        had
    }

    fn pull_d5_peer_delivery(&mut self) -> bool {
        let delivery = self
            .bridge
            .as_ref()
            .and_then(|bridge| bridge.take_one_time_peer_delivery());
        if let Some(delivery) = delivery {
            self.d5_setup.reveal_peer_delivery(delivery);
            self.last_event = RedactedText::from_trusted_safe(
                "one-time peer delivery received (hidden until explicit show)",
            );
            self.add_toast(
                ToastKind::Info,
                "一次性 peer 配置/QR 已就绪（默认隐藏；显式显示/复制后请清理）",
            );
            true
        } else {
            false
        }
    }

    fn apply_d5_event(&mut self, event: D5BridgeEvent) -> bool {
        match event {
            D5BridgeEvent::Device(data) => match *data {
                D5DeviceData::List { devices, sources } => {
                    self.d5_devices = DevicesPage::from_engine(&devices, &sources);
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "devices loaded ({} records)",
                        devices.len()
                    ));
                    true
                }
                D5DeviceData::Detail(Some(record)) => {
                    self.d5_devices.apply_updated(&record);
                    true
                }
                D5DeviceData::Detail(None) => {
                    let message = RedactedText::from_trusted_safe("设备不存在或已删除");
                    self.d5_devices.apply_error(message.as_str());
                    self.record_d5_error("设备详情", message.as_str());
                    true
                }
                D5DeviceData::Command(outcome) => {
                    let text = match &outcome {
                        D5DeviceCommandOutcome::Renamed(record) => {
                            self.d5_devices.apply_updated(record);
                            format!("device renamed/notes saved: {}", record.device_id)
                        }
                        D5DeviceCommandOutcome::Revoked(record) => {
                            self.d5_devices.apply_updated(record);
                            format!("device revoked: {}", record.device_id)
                        }
                        D5DeviceCommandOutcome::Deleted { device_id, deleted } => {
                            if *deleted {
                                self.d5_devices.apply_deleted(device_id);
                            }
                            format!("device deleted={deleted}: {device_id}")
                        }
                    };
                    self.last_event = RedactedText::new(text);
                    true
                }
            },
            D5BridgeEvent::DeviceError { message } => {
                self.d5_devices.apply_error(message.as_str());
                self.last_error = Some(message.clone());
                self.last_event = message.clone();
                self.add_toast(ToastKind::Error, format!("设备操作失败：{message}"));
                self.diagnostics
                    .push(DiagLevel::Error, format!("device error: {message}"));
                true
            }
            D5BridgeEvent::GatewayStatus(event) => match event {
                D5GatewayStatusEvent::Status(status) => {
                    let host_was_running = self.host_service.state() == HostServiceState::Running;
                    let gateway_unhealthy = status.health != "running";
                    self.d5_gateway.apply_status(&status, ui_now_ms());
                    if host_was_running && gateway_unhealthy {
                        // The privileged gateway died or was stopped outside the
                        // app: reconcile owned pf/route/DNS/listener state and
                        // report the verified result instead of assuming success.
                        let _ = self
                            .apply_host_service_event(HostServiceEvent::UncleanShutdownDetected);
                    }
                    self.last_event = RedactedText::from_trusted_safe("gateway status updated");
                    true
                }
                D5GatewayStatusEvent::Error { message } => {
                    self.d5_gateway.apply_error(message.as_str());
                    self.last_error = Some(message.clone());
                    self.last_event = message.clone();
                    self.add_toast(ToastKind::Error, format!("Gateway 状态失败：{message}"));
                    self.diagnostics
                        .push(DiagLevel::Error, format!("gateway status error: {message}"));
                    true
                }
            },
            D5BridgeEvent::GatewayDoctor(response) => {
                let response = *response;
                if let Some(report) = &response.report {
                    self.d5_gateway.apply_doctor(response.transport, report);
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "gateway doctor updated: {}",
                        response.transport.as_str()
                    ));
                } else {
                    let message = response.error.clone().unwrap_or_else(|| {
                        RedactedText::from_trusted_safe("Gateway doctor returned no report")
                    });
                    self.d5_gateway
                        .apply_doctor_error(response.transport, message.as_str());
                    self.last_error = Some(message.clone());
                    self.last_event = message.clone();
                    self.add_toast(
                        ToastKind::Error,
                        format!("Gateway doctor 查询失败：{message}"),
                    );
                    self.diagnostics
                        .push(DiagLevel::Error, format!("gateway doctor error: {message}"));
                }
                true
            }
            D5BridgeEvent::GatewayControl(response) => {
                let response = *response;
                if let Some(outcome) = &response.outcome {
                    self.d5_gateway.apply_control_outcome(outcome);
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "gateway control completed: {}",
                        response.request.action.as_str()
                    ));
                    self.add_toast(
                        ToastKind::Success,
                        "Gateway 控制命令已完成，正在刷新真实状态",
                    );
                }
                if let Some(error) = &response.error {
                    self.d5_gateway.apply_error(error.as_str());
                    self.last_error = Some(error.clone());
                    self.last_event = error.clone();
                    self.add_toast(ToastKind::Error, format!("Gateway 控制失败：{error}"));
                    self.diagnostics
                        .push(DiagLevel::Error, format!("gateway control error: {error}"));
                }
                let _ = self.request_d5_gateway_status();
                let _ = self.request_d5_gateway_doctor(TransportId::SingBox);
                let _ = self.request_d5_gateway_doctor(TransportId::WireGuard);
                true
            }
            D5BridgeEvent::Setup(data) => {
                if let Some(data) = data {
                    let data = *data;
                    self.d5_setup.apply_setup(&data.setup);
                    self.d5_setup.apply_ca_certificate(data.ca_certificate);
                    self.d5_setup.apply_peers(&data.peers);
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "setup/CA/peers loaded ({} peers)",
                        data.peers.len()
                    ));
                }
                true
            }
            D5BridgeEvent::SetupError { message } => {
                self.d5_setup.apply_error(message.as_str());
                self.last_error = Some(message.clone());
                self.last_event = message.clone();
                self.add_toast(ToastKind::Error, format!("Setup 加载失败：{message}"));
                self.diagnostics
                    .push(DiagLevel::Error, format!("setup error: {message}"));
                true
            }
            D5BridgeEvent::PeerAdmin(event) => match event {
                D5PeerAdminEvent::Peers(peers) => {
                    self.d5_setup.apply_peers(&peers);
                    self.last_event =
                        RedactedText::from_trusted_safe(format!("peers loaded: {}", peers.len()));
                    true
                }
                D5PeerAdminEvent::Peer(peer) => {
                    self.last_event = RedactedText::new(format!("peer updated: {}", peer.id));
                    let _ = self.request_d5_setup();
                    true
                }
                D5PeerAdminEvent::ServerRotation(rotation) => {
                    self.last_event = RedactedText::from_trusted_safe(format!(
                        "server key rotated: generation {}",
                        rotation.server_key_generation
                    ));
                    let _ = self.request_d5_setup();
                    true
                }
                D5PeerAdminEvent::EndpointHints(hints) => {
                    self.last_event =
                        RedactedText::from_trusted_safe(format!("endpoint hints: {}", hints.len()));
                    true
                }
                D5PeerAdminEvent::DeliveryReady { peer } => {
                    self.last_event =
                        RedactedText::new(format!("one-time peer delivery ready: {}", peer.id));
                    let _ = self.request_d5_setup();
                    true
                }
                D5PeerAdminEvent::Error { message } => {
                    self.d5_setup.apply_error(message.as_str());
                    self.last_error = Some(message.clone());
                    self.last_event = message.clone();
                    self.add_toast(
                        ToastKind::Error,
                        format!("WireGuard peer 操作失败：{message}"),
                    );
                    self.diagnostics
                        .push(DiagLevel::Error, format!("peer admin error: {message}"));
                    true
                }
            },
        }
    }

    pub fn apply_bridge_events(&mut self, max: usize) -> bool {
        let events = match &self.bridge {
            Some(bridge) => bridge.poll_events(max),
            None => return false,
        };
        let mut changed = false;
        for event in events {
            changed |= self.apply_bridge_event(event);
        }
        changed |= self.pull_d5_peer_delivery();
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
                        self.clear_d5_sensitive();
                        let reason_text = reason.as_ref().map(|value| value.as_str()).unwrap_or("");
                        let stop_failed = reason_text.contains("停止服务失败");
                        let stopped_by_user = self.product_stop_pending && !stop_failed;
                        if stop_failed {
                            self.product_issue = Some(UserIssue::RecoveryFailed);
                            self.product_stopped = false;
                        } else if stopped_by_user {
                            self.product_stopped = true;
                            self.product_issue = None;
                        } else {
                            self.product_stopped = false;
                        }
                        self.product_stop_pending = false;
                        if let Some(reason) = reason {
                            self.last_error = Some(reason.clone());
                        }
                        if previous != ConnectionState::Disconnected {
                            if stopped_by_user {
                                self.add_toast(ToastKind::Info, "服务已停止，网络已恢复");
                            } else if stop_failed {
                                self.add_toast(ToastKind::Error, text.as_str());
                            } else {
                                self.add_toast(ToastKind::Error, text.as_str());
                            }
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
                        self.product_stopped = false;
                        self.product_stop_pending = false;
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
                            self.load_d5_for_route(self.route);
                        }
                    }
                    ConnectionState::Closing | ConnectionState::Closed => {
                        self.traffic.clear_sensitive();
                        self.clear_d5_sensitive();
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
                if self
                    .connection_test
                    .as_ref()
                    .is_some_and(|pending| pending.query_request_id == Some(response.request_id))
                {
                    return self.handle_connection_test_response(&response);
                }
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
            BridgeEvent::D5(event) => self.apply_d5_event(*event),
        }
    }

    pub fn shutdown_bridge(&mut self) -> Option<BridgeShutdownReport> {
        if self.host_service.state() == HostServiceState::Running
            && self.host_service.preferences().quit_behavior == QuitBehavior::StopOnExit
        {
            // Honour the default "stop and restore on exit" preference on the
            // real privileged path before the bridge/process exits.
            let _ = self.apply_host_service_event(HostServiceEvent::AppExiting);
        }
        self.traffic.clear_sensitive();
        self.clear_d5_sensitive();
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

fn empty_setup_info() -> proxybot_core::SetupInfo {
    proxybot_core::SetupInfo {
        platform: std::env::consts::OS.into(),
        data_dir: String::new(),
        passthrough_path: String::new(),
        gateway_supported: cfg!(target_os = "macos"),
        lan_ip: "127.0.0.1".into(),
        quic_policy: "allow".into(),
        proxy_port: 0,
        transparent_port: 0,
        web_port: 0,
        ca_port: 0,
        ca_url: String::new(),
        ca_page_url: String::new(),
        gateway_active: false,
    }
}

fn ui_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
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

#[cfg(test)]
mod ca_port_default_tests {
    use super::*;

    #[test]
    fn desktop_default_ca_port_is_safe_and_env_overrides_it() {
        assert_eq!(DEFAULT_CA_PORT, 8090);
        let default = AppConfig::default();
        assert_eq!(default.ca_port, 8090);
        assert_eq!(default.engine_options().ca_port, 8090);
        assert_eq!(ca_port_from_env(None), 8090);
        assert_eq!(ca_port_from_env(Some("18090")), 18090);
        assert_eq!(ca_port_from_env(Some("0")), 0);
        assert_eq!(ca_port_from_env(Some("not-a-port")), 8090);
        assert_eq!(ca_port_from_env(Some("99999")), 8090);
    }
}
