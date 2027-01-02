//! Typed Tokio engine bridge for the Rune shell.
//!
//! The UI thread only renders `AppState` and drains a bounded event queue in `poll`; it never
//! opens SQLite, TLS sockets, listeners or large files. All backend work runs on a dedicated
//! Tokio runtime owned by `EngineBridge`. Snapshots/events are typed and redacted at this
//! boundary; command admission is bounded and non-blocking; high-frequency coalescible events
//! merge into one queued slot while non-coalescible events are dropped with explicit
//! backpressure counters. Explicit close/cancel joins the task before returning, and Drop is a
//! fallback for headless tests.
//!
//! D2 profile-lease boundary: the desktop shell is not a profile owner and must never open the
//! Lite profile database/CA/listeners from the UI thread. When a later D4/D5 host wires a real
//! `proxybot-engine` backend, the profile lease must be acquired before starting the bridge
//! and retained by a bridge-owned resource guard that is dropped only after the task has been
//! cancelled and joined (the `BridgeBackend` drop marker in tests models that release order).

use crate::d5_bridge::{
    D5BridgeEvent, D5DeviceData, D5DeviceRequest, D5GatewayControlResponse,
    D5GatewayDoctorResponse, D5GatewayStatusEvent, D5PeerAdminEvent, D5SetupData,
};
use crate::doctor::GatewayDoctorReport;
use crate::redaction::{RedactedText, redact_text};
pub use crate::traffic::{
    TrafficDetailRequest, TrafficDetailResponse, TrafficDetailView, TrafficExportRequest,
    TrafficExportResponse, TrafficExportResult, TrafficFailure, TrafficLiveBatch, TrafficQueryData,
    TrafficQueryRequest, TrafficQueryResponse, TrafficRow,
};
use proxybot_core::{
    GatewayControlOutcome, GatewayControlRequest, GatewayUiStatus, SourceGroups, TransportId,
};
use proxybot_engine::gateway::wireguard_peer::{PeerDelivery, PeerSummary};
use proxybot_engine::{PeerAdminCommand, PeerAdminResponse};
use rune::Waker;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub const BRIDGE_CAPACITY: usize = 8;
pub const BRIDGE_POLL_BATCH: usize = 4;
pub const BRIDGE_COMMAND_CAPACITY: usize = 16;
pub const DEFAULT_HEARTBEAT_MS: u64 = 250;
pub const DEFAULT_REFRESH_DELAY_MS: u64 = 90;
pub const DEFAULT_RECONNECT_DELAY_MS: u64 = 140;
pub const DEFAULT_WORKER_EVENT_REFRESH_MS: u64 = 25;
pub const DEFAULT_TRAFFIC_ROWS: usize = 10_000;
pub const BRIDGE_SHUTDOWN_TIMEOUT_MS: u64 = 2_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeConfig {
    pub event_capacity: usize,
    pub poll_batch: usize,
    pub command_capacity: usize,
    pub heartbeat_ms: u64,
    pub refresh_delay_ms: u64,
    pub reconnect_delay_ms: u64,
    pub worker_event_refresh_ms: u64,
    pub traffic_rows: usize,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            event_capacity: BRIDGE_CAPACITY,
            poll_batch: BRIDGE_POLL_BATCH,
            command_capacity: BRIDGE_COMMAND_CAPACITY,
            heartbeat_ms: DEFAULT_HEARTBEAT_MS,
            refresh_delay_ms: DEFAULT_REFRESH_DELAY_MS,
            reconnect_delay_ms: DEFAULT_RECONNECT_DELAY_MS,
            worker_event_refresh_ms: DEFAULT_WORKER_EVENT_REFRESH_MS,
            traffic_rows: DEFAULT_TRAFFIC_ROWS,
        }
    }
}

impl BridgeConfig {
    pub fn with_heartbeat_ms(mut self, ms: u64) -> Self {
        self.heartbeat_ms = ms;
        self
    }

    pub fn with_event_capacity(mut self, capacity: usize) -> Self {
        self.event_capacity = capacity.max(1);
        self
    }

    pub fn with_command_capacity(mut self, capacity: usize) -> Self {
        self.command_capacity = capacity.max(1);
        self
    }

    pub fn with_refresh_delay_ms(mut self, ms: u64) -> Self {
        self.refresh_delay_ms = ms;
        self
    }

    pub fn with_reconnect_delay_ms(mut self, ms: u64) -> Self {
        self.reconnect_delay_ms = ms;
        self
    }

    pub fn with_traffic_rows(mut self, rows: usize) -> Self {
        self.traffic_rows = rows;
        self
    }

    pub fn with_worker_event_refresh_ms(mut self, ms: u64) -> Self {
        self.worker_event_refresh_ms = ms;
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ConnectionState {
    Connecting = 0,
    Connected = 1,
    Disconnected = 2,
    Reconnecting = 3,
    Closing = 4,
    Closed = 5,
}

impl ConnectionState {
    fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Connecting,
            1 => Self::Connected,
            2 => Self::Disconnected,
            3 => Self::Reconnecting,
            4 => Self::Closing,
            _ => Self::Closed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Connecting => "连接中",
            Self::Connected => "已连接",
            Self::Disconnected => "已断开",
            Self::Reconnecting => "重连中",
            Self::Closing => "关闭中",
            Self::Closed => "已关闭",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationKind {
    Refresh,
    ClearTraffic,
    Reconnect,
}

impl OperationKind {
    pub fn code(self) -> u8 {
        match self {
            Self::Refresh => 1,
            Self::ClearTraffic => 2,
            Self::Reconnect => 3,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Refresh),
            2 => Some(Self::ClearTraffic),
            3 => Some(Self::Reconnect),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Refresh => "刷新快照",
            Self::ClearTraffic => "清除流量",
            Self::Reconnect => "重连",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperationOutcome {
    Completed { message: RedactedText },
    Cancelled,
    Failed { message: RedactedText },
    Rejected { reason: RedactedText },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BridgeMetrics {
    pub seq: u64,
    pub traffic_events: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySummary {
    pub state: String,
    pub transport: String,
    pub active_peers: u32,
    pub detail: RedactedText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRow {
    pub client_ip: String,
    pub source_type: String,
    pub identity_source: String,
    pub confidence: String,
    pub device_id: String,
    pub count: u64,
    pub last_ts_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSummary {
    pub id: String,
    pub display_name: String,
    pub transport: String,
    pub status: String,
    pub confidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileSummary {
    pub label: String,
    pub ownership: String,
    pub schema_generation: u32,
    pub schema_min_reader: u32,
    pub schema_max_writer: u32,
    pub path: String,
    pub ca_fingerprint_sha256: String,
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupSummary {
    pub platform: String,
    pub proxy_port: u16,
    pub transparent_port: u16,
    pub web_port: u16,
    pub ca_port: u16,
    pub lan_hint: String,
}

/// Typed, non-sensitive snapshot rendered by placeholders. It intentionally has no body,
/// header, token, CA-key or peer-config fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppSnapshot {
    pub revision: u64,
    pub captured_at_ms: u64,
    pub profile: ProfileSummary,
    pub traffic: Vec<TrafficRow>,
    pub sources: Vec<SourceRow>,
    pub devices: Vec<DeviceSummary>,
    pub gateway: GatewaySummary,
    pub setup: SetupSummary,
    pub capabilities: Vec<String>,
}

impl AppSnapshot {
    #[cfg(test)]
    pub fn empty_loading_placeholder() -> Self {
        Self {
            revision: 0,
            captured_at_ms: 0,
            profile: ProfileSummary {
                label: "default".into(),
                ownership: "D2 profile lease boundary (UI thread never opens the profile)".into(),
                schema_generation: 1,
                schema_min_reader: 1,
                schema_max_writer: 1,
                path: String::new(),
                ca_fingerprint_sha256: String::new(),
                notices: Vec::new(),
            },
            traffic: Vec::new(),
            sources: Vec::new(),
            devices: Vec::new(),
            gateway: GatewaySummary {
                state: "加载中".into(),
                transport: "placeholder".into(),
                active_peers: 0,
                detail: RedactedText::from_trusted_safe("等待后台快照"),
            },
            setup: SetupSummary {
                platform: std::env::consts::OS.into(),
                proxy_port: 8088,
                transparent_port: 8089,
                web_port: 8899,
                ca_port: 8090,
                lan_hint: "127.0.0.1".into(),
            },
            capabilities: vec![
                "proxy".into(),
                "transparent".into(),
                "tls_mitm".into(),
                "web_ui".into(),
            ],
        }
    }
}

/// Typed bridge events delivered to `poll`. The queue is bounded/coalescible by variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    Snapshot(Box<AppSnapshot>),
    SnapshotError {
        kind: BackendErrorKind,
        message: RedactedText,
    },
    Heartbeat {
        seq: u64,
    },
    Metrics(BridgeMetrics),
    Connection {
        state: ConnectionState,
        reason: Option<RedactedText>,
    },
    Operation {
        id: u64,
        kind: OperationKind,
        outcome: OperationOutcome,
    },
    TrafficQuery(Box<TrafficQueryResponse>),
    TrafficDetail(Box<TrafficDetailResponse>),
    TrafficExport(Box<TrafficExportResponse>),
    TrafficLive(TrafficLiveBatch),
    D5(Box<D5BridgeEvent>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EventClass {
    CoalesceMetrics,
    CoalesceSnapshot,
    CoalesceTrafficLive,
    NonCoalescible,
}

fn event_class(event: &BridgeEvent) -> EventClass {
    match event {
        BridgeEvent::Metrics(_) => EventClass::CoalesceMetrics,
        BridgeEvent::Snapshot(_) => EventClass::CoalesceSnapshot,
        BridgeEvent::TrafficLive(_) => EventClass::CoalesceTrafficLive,
        BridgeEvent::SnapshotError { .. }
        | BridgeEvent::Heartbeat { .. }
        | BridgeEvent::Connection { .. }
        | BridgeEvent::Operation { .. }
        | BridgeEvent::TrafficQuery(_)
        | BridgeEvent::TrafficDetail(_)
        | BridgeEvent::TrafficExport(_)
        | BridgeEvent::D5(_) => EventClass::NonCoalescible,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeSubmitError {
    QueueFull { capacity: usize },
    Closing,
    Closed,
    NotConnected { state: ConnectionState },
    AlreadyDisconnected,
    AlreadyConnected,
    AlreadyReconnecting,
    OperationInProgress { kind: OperationKind },
    NoOperationInProgress,
    BackendUnavailable,
}

impl BridgeSubmitError {
    pub fn label(&self) -> String {
        match self {
            Self::QueueFull { capacity } => format!("桥接命令队列已满（容量 {capacity}）"),
            Self::Closing => "桥接正在关闭，命令已拒绝".into(),
            Self::Closed => "桥接已关闭，命令已拒绝".into(),
            Self::NotConnected { state } => format!("当前未连接（{}），命令已拒绝", state.label()),
            Self::AlreadyDisconnected => "桥接已断开，无需重复断开".into(),
            Self::AlreadyConnected => "桥接已连接，无需重连".into(),
            Self::AlreadyReconnecting => "桥接正在重连，请稍候".into(),
            Self::OperationInProgress { kind } => {
                format!("操作进行中（{}），重复请求已拒绝", kind.label())
            }
            Self::NoOperationInProgress => "当前没有可取消的操作".into(),
            Self::BackendUnavailable => "桥接后台不可用".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendErrorKind {
    ProfileBusy,
    ProfileSchema,
    Profile,
    Runtime,
    Storage,
    Backend,
}

impl BackendErrorKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ProfileBusy => "profile_busy",
            Self::ProfileSchema => "profile_schema",
            Self::Profile => "profile_error",
            Self::Runtime => "runtime_error",
            Self::Storage => "storage_error",
            Self::Backend => "backend_error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeBackendError {
    pub kind: BackendErrorKind,
    pub message: String,
}

impl BridgeBackendError {
    pub fn new(kind: BackendErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for BridgeBackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind.label(), self.message)
    }
}

/// Real engine worker events forwarded to the bridge task. They carry metadata
/// only; the bridge coalesces them into metrics and throttled snapshot refreshes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeBackendEvent {
    Traffic { row: Box<TrafficRow> },
    Ws,
    Lagged { skipped: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeCommand {
    Refresh,
    ClearTraffic,
    CancelOperation,
    Disconnect,
    Reconnect,
    /// Stop the real capture/gateway runtime (restoring listeners/system state)
    /// while keeping the UI alive; a later Reconnect reopens it. Added for the
    /// user-facing "停止并恢复" primary action (MIN-95).
    StopService,
    TrafficQuery(TrafficQueryRequest),
    TrafficDetail(TrafficDetailRequest),
    TrafficExport(TrafficExportRequest),
    D5Device(D5DeviceRequest),
    D5GatewayStatus,
    D5GatewayControl(GatewayControlRequest),
    D5GatewayDoctor(TransportId),
    D5Setup,
    D5PeerAdmin {
        command: PeerAdminCommand,
        confirmed: bool,
    },
    /// Test/performance hook: enqueue `count` coalescible metric events on the Tokio task.
    #[allow(dead_code)]
    StressEvents {
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BridgeStatsSnapshot {
    pub produced: u64,
    pub coalesced: u64,
    pub dropped_full: u64,
    pub received: u64,
    pub enqueued: u64,
    pub queue_len: usize,
    pub peak_queue: u64,
    pub commands_submitted: u64,
    pub commands_accepted: u64,
    pub commands_rejected: u64,
    pub operations_started: u64,
    pub operations_completed: u64,
    pub operations_failed: u64,
    pub operations_cancelled: u64,
    pub operations_rejected: u64,
    pub reconnects: u64,
    pub tasks_started: u64,
    pub tasks_stopped: bool,
    pub bridge_closed: bool,
}

#[derive(Default)]
pub struct BridgeCounters {
    produced: AtomicU64,
    coalesced: AtomicU64,
    dropped_full: AtomicU64,
    received: AtomicU64,
    enqueued: AtomicU64,
    peak_queue: AtomicU64,
    commands_submitted: AtomicU64,
    commands_accepted: AtomicU64,
    commands_rejected: AtomicU64,
    operations_started: AtomicU64,
    operations_completed: AtomicU64,
    operations_failed: AtomicU64,
    operations_cancelled: AtomicU64,
    operations_rejected: AtomicU64,
    reconnects: AtomicU64,
    tasks_started: AtomicU64,
    tasks_stopped: AtomicBool,
}

impl BridgeCounters {
    pub fn snapshot(&self, queue_len: usize) -> BridgeStatsSnapshot {
        BridgeStatsSnapshot {
            produced: self.produced.load(Ordering::SeqCst),
            coalesced: self.coalesced.load(Ordering::SeqCst),
            dropped_full: self.dropped_full.load(Ordering::SeqCst),
            received: self.received.load(Ordering::SeqCst),
            enqueued: self.enqueued.load(Ordering::SeqCst),
            queue_len,
            peak_queue: self.peak_queue.load(Ordering::SeqCst),
            commands_submitted: self.commands_submitted.load(Ordering::SeqCst),
            commands_accepted: self.commands_accepted.load(Ordering::SeqCst),
            commands_rejected: self.commands_rejected.load(Ordering::SeqCst),
            operations_started: self.operations_started.load(Ordering::SeqCst),
            operations_completed: self.operations_completed.load(Ordering::SeqCst),
            operations_failed: self.operations_failed.load(Ordering::SeqCst),
            operations_cancelled: self.operations_cancelled.load(Ordering::SeqCst),
            operations_rejected: self.operations_rejected.load(Ordering::SeqCst),
            reconnects: self.reconnects.load(Ordering::SeqCst),
            tasks_started: self.tasks_started.load(Ordering::SeqCst),
            tasks_stopped: self.tasks_stopped.load(Ordering::SeqCst),
            bridge_closed: self.tasks_stopped.load(Ordering::SeqCst),
        }
    }
}

#[derive(Debug, Default)]
struct QueueInner {
    events: VecDeque<BridgeEvent>,
    closed: bool,
}

/// Bounded event queue shared between the Tokio task and the UI poll pass.
pub struct BridgeQueue {
    inner: Mutex<QueueInner>,
    capacity: usize,
    counters: Arc<BridgeCounters>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PushOutcome {
    Sent,
    Replaced,
    DroppedFull,
    Closed,
}

impl BridgeQueue {
    fn new(capacity: usize, counters: Arc<BridgeCounters>) -> Self {
        Self {
            inner: Mutex::new(QueueInner::default()),
            capacity: capacity.max(1),
            counters,
        }
    }

    fn push(&self, event: BridgeEvent) -> PushOutcome {
        self.counters.produced.fetch_add(1, Ordering::SeqCst);
        let class = event_class(&event);
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if inner.closed {
            return PushOutcome::Closed;
        }
        if matches!(
            class,
            EventClass::CoalesceMetrics
                | EventClass::CoalesceSnapshot
                | EventClass::CoalesceTrafficLive
        ) {
            let existing = inner.events.iter().position(|queued| {
                matches!(
                    (event_class(queued), class),
                    (EventClass::CoalesceMetrics, EventClass::CoalesceMetrics)
                        | (EventClass::CoalesceSnapshot, EventClass::CoalesceSnapshot)
                        | (
                            EventClass::CoalesceTrafficLive,
                            EventClass::CoalesceTrafficLive
                        )
                )
            });
            if let Some(index) = existing {
                match event {
                    BridgeEvent::TrafficLive(incoming) => {
                        if let Some(BridgeEvent::TrafficLive(existing)) =
                            inner.events.get_mut(index)
                        {
                            existing.merge_from(incoming);
                        }
                    }
                    other => {
                        inner.events[index] = other;
                    }
                }
                self.counters.coalesced.fetch_add(1, Ordering::SeqCst);
                return PushOutcome::Replaced;
            }
        }
        if inner.events.len() >= self.capacity {
            self.counters.dropped_full.fetch_add(1, Ordering::SeqCst);
            return PushOutcome::DroppedFull;
        }
        inner.events.push_back(event);
        let len = inner.events.len() as u64;
        self.counters.enqueued.fetch_add(1, Ordering::SeqCst);
        let mut peak = self.counters.peak_queue.load(Ordering::Relaxed);
        while len > peak {
            match self.counters.peak_queue.compare_exchange_weak(
                peak,
                len,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => peak = observed,
            }
        }
        PushOutcome::Sent
    }

    fn drain(&self, max: usize) -> Vec<BridgeEvent> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let count = max.min(inner.events.len());
        let mut events = Vec::with_capacity(count);
        for _ in 0..count {
            if let Some(event) = inner.events.pop_front() {
                events.push(event);
            }
        }
        self.counters
            .received
            .fetch_add(events.len() as u64, Ordering::SeqCst);
        events
    }

    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .events
            .len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn close(&self) {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .closed = true;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeShutdownReport {
    pub joined: bool,
    pub tasks_stopped: bool,
    pub bridge_closed: bool,
    pub state: ConnectionState,
    pub pending_cancelled: bool,
}

/// Injectable engine backend contract. Production code uses the real
/// `crate::engine_backend::EngineBackend` (Engine/Store/ProfileLease/CaptureRuntime) through a
/// dedicated `pb2-engine-backend` worker thread owned by the bridge task. The mock backend is
/// compiled only under `cfg(test)` and is never a production fallback.
pub trait BridgeBackend: Send + 'static {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError>;
    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        self.refresh_snapshot()
    }
    /// Optional real engine worker event stream (request/ws notifications). The
    /// bridge coalesces these into metrics and throttled snapshot refreshes.
    fn take_event_stream(&mut self) -> Option<mpsc::Receiver<BridgeBackendEvent>> {
        None
    }
    /// Bounded typed traffic list query using Query::ListRequests/ListFilter/
    /// PageCursor. Real engine supplies the production mapping; test backends
    /// may fall back to their snapshot rows.
    fn traffic_query(
        &mut self,
        request: TrafficQueryRequest,
    ) -> Result<TrafficQueryData, BridgeBackendError> {
        let snapshot = self.refresh_snapshot()?;
        let mut matching: Vec<TrafficRow> = snapshot
            .traffic
            .into_iter()
            .filter(|row| request.filter.matches_row(row))
            .collect();
        matching.sort_by(|a, b| b.ts_ms.cmp(&a.ts_ms).then_with(|| b.id.cmp(&a.id)));
        let limit = request.limit.clamp(1, 1_000);
        let cursor = match request.cursor.as_deref() {
            Some(raw) => Some(proxybot_core::PageCursor::parse(raw).ok_or_else(|| {
                BridgeBackendError::new(BackendErrorKind::Storage, "invalid cursor")
            })?),
            None => None,
        };
        let total = matching.len() as u64;
        let filtered: Vec<TrafficRow> = matching
            .into_iter()
            .filter(|row| match cursor {
                Some(cursor) => {
                    row.ts_ms < cursor.ts || (row.ts_ms == cursor.ts && row.id < cursor.id as u64)
                }
                None => true,
            })
            .collect();
        let has_more = filtered.len() > limit;
        let page: Vec<TrafficRow> = filtered.into_iter().take(limit).collect();
        let next_cursor = if has_more {
            page.last()
                .and_then(crate::traffic::cursor_from_row)
                .map(|c| c.encode())
        } else {
            None
        };
        Ok(TrafficQueryData {
            rows: page,
            next_cursor,
            total,
            total_exact: true,
            scan_limited: false,
        })
    }

    fn traffic_detail(
        &mut self,
        request: TrafficDetailRequest,
    ) -> Result<Option<TrafficDetailView>, BridgeBackendError> {
        let _ = request;
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "traffic detail is not available for this backend",
        ))
    }

    fn traffic_export(
        &mut self,
        request: TrafficExportRequest,
    ) -> Result<TrafficExportResult, BridgeBackendError> {
        let _ = request;
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "traffic export is not available for this backend",
        ))
    }

    fn d5_device(&mut self, request: D5DeviceRequest) -> Result<D5DeviceData, BridgeBackendError> {
        match request {
            D5DeviceRequest::List => Ok(D5DeviceData::List {
                devices: Vec::new(),
                sources: SourceGroups {
                    sources: Vec::new(),
                    unknown_count: 0,
                },
            }),
            D5DeviceRequest::Detail { .. } => Ok(D5DeviceData::Detail(None)),
            D5DeviceRequest::Execute(_) => Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "device administration is not available for this backend",
            )),
        }
    }

    fn d5_gateway_status(&mut self) -> Result<Option<GatewayUiStatus>, BridgeBackendError> {
        Ok(None)
    }

    /// Read-only engine compatibility doctor for one explicit transport.
    /// Implementations must not start/stop a gateway, elevate privileges or
    /// include secrets in the report.
    fn d5_gateway_doctor(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayDoctorReport, BridgeBackendError> {
        let _ = transport;
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "Gateway doctor is not available for this backend",
        ))
    }

    fn d5_gateway_control(
        &mut self,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, BridgeBackendError> {
        let _ = request;
        Err(BridgeBackendError::new(
            BackendErrorKind::Backend,
            "Gateway control is not available for this backend",
        ))
    }

    fn d5_setup(&mut self) -> Result<Option<D5SetupData>, BridgeBackendError> {
        Ok(None)
    }

    fn d5_peer_admin(
        &mut self,
        command: PeerAdminCommand,
        confirmed: bool,
    ) -> Result<PeerAdminResponse, BridgeBackendError> {
        let _ = confirmed;
        match command {
            PeerAdminCommand::List => Ok(PeerAdminResponse::Peers(Vec::new())),
            PeerAdminCommand::EndpointHints => Ok(PeerAdminResponse::EndpointHints(Vec::new())),
            _ => Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "WireGuard peer administration is not available for this backend",
            )),
        }
    }

    /// Stop the user-visible service (listeners/gateway/network state) while
    /// keeping the backend object alive so a later reconnect can reopen it.
    /// Must restore network state or return an honest error (never pretend).
    fn stop_service(&mut self) -> Result<(), BridgeBackendError> {
        Ok(())
    }

    /// Explicitly stop/join backend resources (engine/runtime/lease guard) on
    /// the backend worker thread before the worker reports stopped.
    fn shutdown(&mut self) {}
}

impl<T: BridgeBackend + ?Sized> BridgeBackend for Box<T> {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        (**self).initial_snapshot()
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        (**self).refresh_snapshot()
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        (**self).clear_traffic()
    }

    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        (**self).reconnect_snapshot()
    }

    fn take_event_stream(&mut self) -> Option<mpsc::Receiver<BridgeBackendEvent>> {
        (**self).take_event_stream()
    }

    fn traffic_query(
        &mut self,
        request: TrafficQueryRequest,
    ) -> Result<TrafficQueryData, BridgeBackendError> {
        (**self).traffic_query(request)
    }

    fn traffic_detail(
        &mut self,
        request: TrafficDetailRequest,
    ) -> Result<Option<TrafficDetailView>, BridgeBackendError> {
        (**self).traffic_detail(request)
    }

    fn traffic_export(
        &mut self,
        request: TrafficExportRequest,
    ) -> Result<TrafficExportResult, BridgeBackendError> {
        (**self).traffic_export(request)
    }

    fn d5_device(&mut self, request: D5DeviceRequest) -> Result<D5DeviceData, BridgeBackendError> {
        (**self).d5_device(request)
    }

    fn d5_gateway_status(&mut self) -> Result<Option<GatewayUiStatus>, BridgeBackendError> {
        (**self).d5_gateway_status()
    }

    fn d5_gateway_doctor(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayDoctorReport, BridgeBackendError> {
        (**self).d5_gateway_doctor(transport)
    }

    fn d5_gateway_control(
        &mut self,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, BridgeBackendError> {
        (**self).d5_gateway_control(request)
    }

    fn d5_setup(&mut self) -> Result<Option<D5SetupData>, BridgeBackendError> {
        (**self).d5_setup()
    }

    fn d5_peer_admin(
        &mut self,
        command: PeerAdminCommand,
        confirmed: bool,
    ) -> Result<PeerAdminResponse, BridgeBackendError> {
        (**self).d5_peer_admin(command, confirmed)
    }

    fn stop_service(&mut self) -> Result<(), BridgeBackendError> {
        (**self).stop_service()
    }

    fn shutdown(&mut self) {
        (**self).shutdown();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BackendRequestKind {
    Initial,
    Refresh,
    Clear,
    Reconnect,
    StopService,
    TrafficQuery(TrafficQueryRequest),
    TrafficDetail(TrafficDetailRequest),
    TrafficExport(TrafficExportRequest),
    D5Device(D5DeviceRequest),
    D5GatewayStatus,
    D5GatewayControl(GatewayControlRequest),
    D5GatewayDoctor(TransportId),
    D5Setup,
    D5PeerAdmin {
        command: PeerAdminCommand,
        confirmed: bool,
    },
    Shutdown,
}

struct BackendRequest {
    kind: BackendRequestKind,
    reply: oneshot::Sender<BackendReply>,
}

enum TrafficBackendReply {
    Query(Box<TrafficQueryData>),
    Detail(Box<Option<TrafficDetailView>>),
    Export(Box<TrafficExportResult>),
}

enum D5BackendReply {
    Device(D5DeviceData),
    GatewayStatus(Option<Box<GatewayUiStatus>>),
    GatewayControl(GatewayControlOutcome),
    GatewayDoctor(Box<GatewayDoctorReport>),
    Setup(Option<D5SetupData>),
    PeerAdmin(PeerAdminResponse),
}

struct BackendReply {
    result: Result<Option<AppSnapshot>, BridgeBackendError>,
    events: Option<mpsc::Receiver<BridgeBackendEvent>>,
    traffic: Option<Result<TrafficBackendReply, BridgeBackendError>>,
    d5: Option<Result<D5BackendReply, BridgeBackendError>>,
}

/// Dedicated blocking worker owning the synchronous engine/runtime APIs so no
/// DB/TLS/socket work runs on the Rune UI thread or the Tokio async worker.
fn spawn_backend_worker<B: BridgeBackend>(
    backend: B,
) -> Result<
    (
        std_mpsc::Sender<BackendRequest>,
        std::thread::JoinHandle<()>,
    ),
    String,
> {
    let (tx, rx) = std_mpsc::channel::<BackendRequest>();
    let handle = std::thread::Builder::new()
        .name("pb2-engine-backend".into())
        .spawn(move || {
            let mut backend = Some(backend);
            while let Ok(request) = rx.recv() {
                let BackendRequest { kind, reply } = request;
                match kind {
                    BackendRequestKind::Initial => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.initial_snapshot();
                        let events = if result.is_ok() {
                            b.take_event_stream()
                        } else {
                            None
                        };
                        let _ = reply.send(BackendReply {
                            result: result.map(Some),
                            events,
                            traffic: None,
                            d5: None,
                        });
                    }
                    BackendRequestKind::Refresh => {
                        let Some(b) = backend.as_mut() else { break };
                        let _ = reply.send(BackendReply {
                            result: b.refresh_snapshot().map(Some),
                            events: None,
                            traffic: None,
                            d5: None,
                        });
                    }
                    BackendRequestKind::Clear => {
                        let Some(b) = backend.as_mut() else { break };
                        let _ = reply.send(BackendReply {
                            result: b.clear_traffic().map(Some),
                            events: None,
                            traffic: None,
                            d5: None,
                        });
                    }
                    BackendRequestKind::Reconnect => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.reconnect_snapshot();
                        let events = if result.is_ok() {
                            b.take_event_stream()
                        } else {
                            None
                        };
                        let _ = reply.send(BackendReply {
                            result: result.map(Some),
                            events,
                            traffic: None,
                            d5: None,
                        });
                    }
                    BackendRequestKind::StopService => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.stop_service();
                        let _ = reply.send(BackendReply {
                            result: result.map(|_| None),
                            events: None,
                            traffic: None,
                            d5: None,
                        });
                    }
                    BackendRequestKind::TrafficQuery(traffic_request) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.traffic_query(traffic_request);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: Some(
                                result.map(|data| TrafficBackendReply::Query(Box::new(data))),
                            ),
                            d5: None,
                        });
                    }
                    BackendRequestKind::TrafficDetail(traffic_request) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.traffic_detail(traffic_request);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: Some(
                                result.map(|detail| TrafficBackendReply::Detail(Box::new(detail))),
                            ),
                            d5: None,
                        });
                    }
                    BackendRequestKind::TrafficExport(traffic_request) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.traffic_export(traffic_request);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: Some(
                                result.map(|result| TrafficBackendReply::Export(Box::new(result))),
                            ),
                            d5: None,
                        });
                    }
                    BackendRequestKind::D5Device(request) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_device(request);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: Some(result.map(D5BackendReply::Device)),
                        });
                    }
                    BackendRequestKind::D5GatewayStatus => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_gateway_status();
                        let _ =
                            reply.send(BackendReply {
                                result: Ok(None),
                                events: None,
                                traffic: None,
                                d5: Some(result.map(|status| {
                                    D5BackendReply::GatewayStatus(status.map(Box::new))
                                })),
                            });
                    }
                    BackendRequestKind::D5GatewayControl(request) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_gateway_control(request);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: Some(result.map(D5BackendReply::GatewayControl)),
                        });
                    }
                    BackendRequestKind::D5GatewayDoctor(transport) => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_gateway_doctor(transport);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: Some(
                                result
                                    .map(|report| D5BackendReply::GatewayDoctor(Box::new(report))),
                            ),
                        });
                    }
                    BackendRequestKind::D5Setup => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_setup();
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: Some(result.map(D5BackendReply::Setup)),
                        });
                    }
                    BackendRequestKind::D5PeerAdmin { command, confirmed } => {
                        let Some(b) = backend.as_mut() else { break };
                        let result = b.d5_peer_admin(command, confirmed);
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: Some(result.map(D5BackendReply::PeerAdmin)),
                        });
                    }
                    BackendRequestKind::Shutdown => {
                        if let Some(mut b) = backend.take() {
                            b.shutdown();
                            drop(b);
                        }
                        let _ = reply.send(BackendReply {
                            result: Ok(None),
                            events: None,
                            traffic: None,
                            d5: None,
                        });
                        return;
                    }
                }
            }
            if let Some(mut b) = backend.take() {
                b.shutdown();
                drop(b);
            }
        })
        .map_err(|error| format!("backend worker spawn failed: {error}"))?;
    Ok((tx, handle))
}

async fn call_backend(
    tx: &std_mpsc::Sender<BackendRequest>,
    kind: BackendRequestKind,
) -> Result<BackendReply, BridgeBackendError> {
    let (reply_tx, reply_rx) = oneshot::channel();
    tx.send(BackendRequest {
        kind,
        reply: reply_tx,
    })
    .map_err(|_| {
        BridgeBackendError::new(
            BackendErrorKind::Backend,
            "engine backend worker unavailable",
        )
    })?;
    reply_rx.await.map_err(|_| {
        BridgeBackendError::new(BackendErrorKind::Backend, "engine backend worker stopped")
    })
}

fn backend_error_message(error: &BridgeBackendError) -> RedactedText {
    RedactedText::new(format!(
        "{}: {}",
        error.kind.label(),
        redact_text(&error.message)
    ))
}

/// Deterministic cfg(test)-only backend for unit/redaction/queue tests. It is
/// never referenced by production `AppState::default/new` or release gates.
#[cfg(test)]
pub struct MockEngineBackend {
    rows: Vec<TrafficRow>,
    cleared: bool,
    revision: u64,
    initial_error: Option<String>,
    refresh_error: Option<String>,
    clear_error: Option<String>,
    reconnect_error: Option<String>,
    drop_marker: Option<Arc<AtomicBool>>,
    gateway_doctor_singbox: Option<Result<GatewayDoctorReport, String>>,
    gateway_doctor_wireguard: Option<Result<GatewayDoctorReport, String>>,
}

#[cfg(test)]
impl MockEngineBackend {
    pub fn new(rows: usize) -> Self {
        let traffic = (0..rows)
            .map(|index| {
                let summary = proxybot_core::RequestSummary {
                    id: index as i64 + 1,
                    ts: 1_000 + index as i64,
                    client_ip: Some("127.0.0.1".into()),
                    source_type: if index % 4 == 0 {
                        "gateway".into()
                    } else {
                        "local_proxy".into()
                    },
                    peer_ip: None,
                    device_id: None,
                    connection_id: None,
                    identity_source: "unknown".into(),
                    confidence: "unknown".into(),
                    scheme: "http".into(),
                    method: match index % 3 {
                        0 => "GET".into(),
                        1 => "POST".into(),
                        _ => "GET".into(),
                    },
                    host: if index % 2 == 0 {
                        "api.placeholder.invalid".into()
                    } else {
                        "cdn.placeholder.invalid".into()
                    },
                    path: format!("/api/item/{index}"),
                    status: Some(if index % 11 == 0 { 404 } else { 200 }),
                    duration_ms: Some((index % 97) as u64 + 3),
                    app: None,
                    app_source: None,
                    content_type: None,
                    resp_size: None,
                };
                TrafficRow::from_summary(&summary)
            })
            .collect();
        Self {
            rows: traffic,
            cleared: false,
            revision: 1,
            initial_error: None,
            refresh_error: None,
            clear_error: None,
            reconnect_error: None,
            drop_marker: None,
            gateway_doctor_singbox: None,
            gateway_doctor_wireguard: None,
        }
    }

    pub fn with_drop_marker(mut self, marker: Arc<AtomicBool>) -> Self {
        self.drop_marker = Some(marker);
        self
    }

    pub fn with_gateway_doctor(
        mut self,
        transport: TransportId,
        result: Result<GatewayDoctorReport, String>,
    ) -> Self {
        match transport {
            TransportId::SingBox => self.gateway_doctor_singbox = Some(result),
            TransportId::WireGuard => self.gateway_doctor_wireguard = Some(result),
        }
        self
    }

    fn build_snapshot(&mut self) -> AppSnapshot {
        let revision = self.revision;
        self.revision += 1;
        let captured_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        let traffic = if self.cleared {
            Vec::new()
        } else {
            self.rows.clone()
        };
        AppSnapshot {
            revision,
            captured_at_ms,
            profile: ProfileSummary {
                label: "default".into(),
                ownership: "D2 profile lease boundary (UI thread never opens the profile)".into(),
                schema_generation: 1,
                schema_min_reader: 1,
                schema_max_writer: 1,
                path: String::new(),
                ca_fingerprint_sha256: String::new(),
                notices: Vec::new(),
            },
            traffic,
            sources: vec![SourceRow {
                client_ip: "127.0.0.1".into(),
                source_type: "local_proxy".into(),
                identity_source: "unknown".into(),
                confidence: "unknown".into(),
                device_id: "-".into(),
                count: self.rows.len() as u64,
                last_ts_ms: 0,
            }],
            devices: vec![
                DeviceSummary {
                    id: "dev-placeholder-1".into(),
                    display_name: "测试设备 iPhone".into(),
                    transport: "wireguard".into(),
                    status: "active".into(),
                    confidence: "confirmed".into(),
                },
                DeviceSummary {
                    id: "dev-placeholder-2".into(),
                    display_name: "安卓测试机".into(),
                    transport: "singbox".into(),
                    status: "active".into(),
                    confidence: "inferred".into(),
                },
            ],
            gateway: GatewaySummary {
                state: "未启动".into(),
                transport: "placeholder".into(),
                active_peers: 1,
                detail: RedactedText::from_trusted_safe("Gateway runtime 占位；完整控制留待 D4/D5"),
            },
            setup: SetupSummary {
                platform: std::env::consts::OS.into(),
                proxy_port: 8088,
                transparent_port: 8089,
                web_port: 8899,
                ca_port: 8090,
                lan_hint: "127.0.0.1".into(),
            },
            capabilities: vec![
                "proxy".into(),
                "transparent".into(),
                "tls_mitm".into(),
                "web_ui".into(),
                "device_ca_page".into(),
            ],
        }
    }
}

#[cfg(test)]
impl Drop for MockEngineBackend {
    fn drop(&mut self) {
        if let Some(marker) = &self.drop_marker {
            marker.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
impl BridgeBackend for MockEngineBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        if let Some(error) = &self.initial_error {
            return Err(BridgeBackendError::new(BackendErrorKind::Backend, error));
        }
        Ok(self.build_snapshot())
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        if let Some(error) = &self.refresh_error {
            return Err(BridgeBackendError::new(BackendErrorKind::Backend, error));
        }
        Ok(self.build_snapshot())
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        if let Some(error) = &self.clear_error {
            return Err(BridgeBackendError::new(BackendErrorKind::Backend, error));
        }
        self.cleared = true;
        Ok(self.build_snapshot())
    }

    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        if let Some(error) = &self.reconnect_error {
            return Err(BridgeBackendError::new(BackendErrorKind::Backend, error));
        }
        Ok(self.build_snapshot())
    }

    fn d5_gateway_doctor(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayDoctorReport, BridgeBackendError> {
        let configured = match transport {
            TransportId::SingBox => self.gateway_doctor_singbox.clone(),
            TransportId::WireGuard => self.gateway_doctor_wireguard.clone(),
        };
        configured
            .unwrap_or_else(|| Err("Gateway doctor is not available for this backend".into()))
            .map_err(|error| BridgeBackendError::new(BackendErrorKind::Backend, error))
    }
}

struct PendingOperation {
    id: u64,
    kind: OperationKind,
}

pub struct EngineBridge {
    runtime: Option<tokio::runtime::Runtime>,
    commands: Option<mpsc::Sender<BridgeCommand>>,
    cancel: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
    queue: Arc<BridgeQueue>,
    counters: Arc<BridgeCounters>,
    state: Arc<AtomicU8>,
    pending_op: Arc<AtomicU8>,
    last_report: Option<BridgeShutdownReport>,
    peer_deliveries: Mutex<Option<std_mpsc::Receiver<PeerDelivery>>>,
}

impl EngineBridge {
    #[cfg(test)]
    pub fn start<B: BridgeBackend>(
        config: BridgeConfig,
        backend: B,
        waker: Option<Waker>,
    ) -> Result<Self, String> {
        Self::start_with_counters(config, backend, waker, Arc::new(BridgeCounters::default()))
    }

    pub fn start_with_counters<B: BridgeBackend>(
        config: BridgeConfig,
        backend: B,
        waker: Option<Waker>,
        counters: Arc<BridgeCounters>,
    ) -> Result<Self, String> {
        let queue = Arc::new(BridgeQueue::new(config.event_capacity, counters.clone()));
        let state = Arc::new(AtomicU8::new(ConnectionState::Connecting as u8));
        let pending_op = Arc::new(AtomicU8::new(0));
        let (command_tx, command_rx) =
            mpsc::channel::<BridgeCommand>(config.command_capacity.max(1));
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .thread_name("pb2-tokio-bridge")
            .build()
            .map_err(|error| format!("tokio runtime build failed: {error}"))?;
        let (backend_tx, backend_thread) = spawn_backend_worker(backend)?;
        let (peer_tx, peer_rx) = std_mpsc::sync_channel::<PeerDelivery>(1);
        let task_queue = queue.clone();
        let task_counters = counters.clone();
        let task_state = state.clone();
        let task_pending = pending_op.clone();
        let task_config = config.clone();
        let join = runtime.spawn(async move {
            bridge_task(
                backend_tx,
                backend_thread,
                task_config,
                task_queue,
                task_counters,
                task_state,
                task_pending,
                waker,
                command_rx,
                cancel_rx,
                peer_tx,
            )
            .await;
        });
        Ok(Self {
            runtime: Some(runtime),
            commands: Some(command_tx),
            cancel: Some(cancel_tx),
            join: Some(join),
            queue,
            counters,
            state,
            pending_op,
            last_report: None,
            peer_deliveries: Mutex::new(Some(peer_rx)),
        })
    }

    pub fn state(&self) -> ConnectionState {
        ConnectionState::from_u8(self.state.load(Ordering::SeqCst))
    }

    pub fn queue(&self) -> &Arc<BridgeQueue> {
        &self.queue
    }

    #[cfg(test)]
    pub fn stats(&self) -> BridgeStatsSnapshot {
        self.counters.snapshot(self.queue.len())
    }

    pub fn is_running(&self) -> bool {
        self.runtime.is_some() && !self.counters.tasks_stopped.load(Ordering::SeqCst)
    }

    pub fn poll_events(&self, max: usize) -> Vec<BridgeEvent> {
        self.queue.drain(max.max(1))
    }

    /// Take the one-time peer delivery moved from the backend worker outside
    /// the Clone/Debug/Broadcast event queue. Dropping the receiver (or never
    /// taking it) zeroizes any pending delivery.
    pub fn take_one_time_peer_delivery(&self) -> Option<PeerDelivery> {
        let guard = self.peer_deliveries.lock().ok()?;
        guard.as_ref()?.try_recv().ok()
    }

    pub fn submit(&self, command: BridgeCommand) -> Result<(), BridgeSubmitError> {
        self.counters
            .commands_submitted
            .fetch_add(1, Ordering::SeqCst);
        let result = self.submit_inner(command);
        if let Err(error) = &result {
            self.counters
                .commands_rejected
                .fetch_add(1, Ordering::SeqCst);
            let _ = error;
        }
        result
    }

    fn submit_inner(&self, command: BridgeCommand) -> Result<(), BridgeSubmitError> {
        let state = self.state();
        match state {
            ConnectionState::Closing => return Err(BridgeSubmitError::Closing),
            ConnectionState::Closed => return Err(BridgeSubmitError::Closed),
            _ => {}
        }
        let mut reserved_pending = false;
        match &command {
            BridgeCommand::Refresh | BridgeCommand::ClearTraffic => {
                if state != ConnectionState::Connected {
                    return Err(BridgeSubmitError::NotConnected { state });
                }
                let kind = match command {
                    BridgeCommand::Refresh => OperationKind::Refresh,
                    _ => OperationKind::ClearTraffic,
                };
                if self
                    .pending_op
                    .compare_exchange(0, kind.code(), Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    let current = OperationKind::from_code(self.pending_op.load(Ordering::SeqCst))
                        .unwrap_or(OperationKind::Refresh);
                    return Err(BridgeSubmitError::OperationInProgress { kind: current });
                }
                reserved_pending = true;
            }
            BridgeCommand::Reconnect => match state {
                ConnectionState::Disconnected => {
                    if self
                        .pending_op
                        .compare_exchange(
                            0,
                            OperationKind::Reconnect.code(),
                            Ordering::SeqCst,
                            Ordering::SeqCst,
                        )
                        .is_err()
                    {
                        return Err(BridgeSubmitError::AlreadyReconnecting);
                    }
                    reserved_pending = true;
                }
                ConnectionState::Reconnecting | ConnectionState::Connecting => {
                    return Err(BridgeSubmitError::AlreadyReconnecting);
                }
                ConnectionState::Connected => return Err(BridgeSubmitError::AlreadyConnected),
                ConnectionState::Closing => return Err(BridgeSubmitError::Closing),
                ConnectionState::Closed => return Err(BridgeSubmitError::Closed),
            },
            BridgeCommand::Disconnect => match state {
                ConnectionState::Disconnected => {
                    return Err(BridgeSubmitError::AlreadyDisconnected);
                }
                ConnectionState::Reconnecting => match self.pending_op.load(Ordering::SeqCst) {
                    code if OperationKind::from_code(code) == Some(OperationKind::Reconnect) => {}
                    _ => return Err(BridgeSubmitError::AlreadyReconnecting),
                },
                ConnectionState::Connecting | ConnectionState::Connected => {}
                ConnectionState::Closing => return Err(BridgeSubmitError::Closing),
                ConnectionState::Closed => return Err(BridgeSubmitError::Closed),
            },
            BridgeCommand::StopService => {
                if state != ConnectionState::Connected {
                    return Err(BridgeSubmitError::NotConnected { state });
                }
            }
            BridgeCommand::CancelOperation => {
                if self.pending_op.load(Ordering::SeqCst) == 0 {
                    return Err(BridgeSubmitError::NoOperationInProgress);
                }
            }
            BridgeCommand::TrafficQuery(_)
            | BridgeCommand::TrafficDetail(_)
            | BridgeCommand::TrafficExport(_)
            | BridgeCommand::D5Device(_)
            | BridgeCommand::D5GatewayStatus
            | BridgeCommand::D5GatewayControl(_)
            | BridgeCommand::D5GatewayDoctor(_)
            | BridgeCommand::D5Setup
            | BridgeCommand::D5PeerAdmin { .. }
            | BridgeCommand::StressEvents { .. } => {
                if state != ConnectionState::Connected {
                    return Err(BridgeSubmitError::NotConnected { state });
                }
            }
        }
        let sender = self
            .commands
            .as_ref()
            .ok_or(BridgeSubmitError::BackendUnavailable)?;
        match sender.try_send(command) {
            Ok(()) => {
                self.counters
                    .commands_accepted
                    .fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                if reserved_pending {
                    self.pending_op.store(0, Ordering::SeqCst);
                }
                Err(BridgeSubmitError::QueueFull {
                    capacity: self.commands.as_ref().map_or(0, |tx| tx.max_capacity()),
                })
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                if reserved_pending {
                    self.pending_op.store(0, Ordering::SeqCst);
                }
                Err(if self.state() == ConnectionState::Closed {
                    BridgeSubmitError::Closed
                } else {
                    BridgeSubmitError::Closing
                })
            }
        }
    }

    /// Explicitly close the bridge: signal cancellation, wait (bounded) for
    /// task/backend/engine/runtime/lease teardown, abort on timeout and drop
    /// the Tokio runtime. Idempotent.
    pub fn shutdown(&mut self) -> BridgeShutdownReport {
        if let Some(report) = &self.last_report {
            return report.clone();
        }
        let state_before = self.state();
        self.state
            .store(ConnectionState::Closing as u8, Ordering::SeqCst);
        let pending_before = self.pending_op.swap(0, Ordering::SeqCst) != 0;
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        let mut joined = false;
        if let Some(runtime) = self.runtime.take() {
            if let Some(mut join) = self.join.take() {
                let result = runtime.block_on(async {
                    tokio::time::timeout(
                        Duration::from_millis(BRIDGE_SHUTDOWN_TIMEOUT_MS),
                        &mut join,
                    )
                    .await
                });
                match result {
                    Ok(Ok(())) => joined = true,
                    Ok(Err(_)) => joined = false,
                    Err(_) => {
                        join.abort();
                        let _ = runtime.block_on(async {
                            tokio::time::timeout(Duration::from_millis(200), &mut join).await
                        });
                        joined = false;
                    }
                }
            }
            drop(runtime);
        }
        self.commands = None;
        let tasks_stopped = self.counters.tasks_stopped.load(Ordering::SeqCst);
        self.queue.close();
        if let Ok(mut deliveries) = self.peer_deliveries.lock() {
            deliveries.take();
        }
        self.state
            .store(ConnectionState::Closed as u8, Ordering::SeqCst);
        let report = BridgeShutdownReport {
            joined,
            tasks_stopped,
            bridge_closed: joined && tasks_stopped,
            state: ConnectionState::Closed,
            pending_cancelled: pending_before || state_before == ConnectionState::Connecting,
        };
        self.last_report = Some(report.clone());
        report
    }
}

impl Drop for EngineBridge {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

/// Safely adopt a newly opened backend event stream. A `None` reply keeps
/// the existing receiver (e.g. Disconnect/Reconnect on the same engine); a
/// `Some` reply replaces and drops any old receiver so no stream leaks.
fn adopt_event_stream(
    current: &mut Option<mpsc::Receiver<BridgeBackendEvent>>,
    incoming: Option<mpsc::Receiver<BridgeBackendEvent>>,
) {
    if let Some(rx) = incoming {
        let old = current.replace(rx);
        drop(old);
    }
}

#[allow(clippy::too_many_arguments)]
async fn bridge_task(
    backend_tx: std_mpsc::Sender<BackendRequest>,
    backend_thread: std::thread::JoinHandle<()>,
    config: BridgeConfig,
    queue: Arc<BridgeQueue>,
    counters: Arc<BridgeCounters>,
    state: Arc<AtomicU8>,
    pending_op: Arc<AtomicU8>,
    waker: Option<Waker>,
    mut command_rx: mpsc::Receiver<BridgeCommand>,
    mut cancel_rx: oneshot::Receiver<()>,
    peer_tx: std_mpsc::SyncSender<PeerDelivery>,
) {
    counters.tasks_started.fetch_add(1, Ordering::SeqCst);
    let wake = || {
        if let Some(waker) = &waker {
            waker();
        }
    };
    let mut event_rx: Option<mpsc::Receiver<BridgeBackendEvent>> = None;
    match call_backend(&backend_tx, BackendRequestKind::Initial).await {
        Ok(BackendReply {
            result: Ok(Some(snapshot)),
            events,
            ..
        }) => {
            event_rx = events;
            state.store(ConnectionState::Connected as u8, Ordering::SeqCst);
            queue.push(BridgeEvent::Snapshot(Box::new(snapshot)));
            queue.push(BridgeEvent::Connection {
                state: ConnectionState::Connected,
                reason: None,
            });
        }
        Ok(BackendReply {
            result: Err(error), ..
        }) => {
            state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
            let message = backend_error_message(&error);
            queue.push(BridgeEvent::SnapshotError {
                kind: error.kind,
                message: message.clone(),
            });
            queue.push(BridgeEvent::Connection {
                state: ConnectionState::Disconnected,
                reason: Some(message),
            });
        }
        Ok(_) => {
            state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
            let error = BridgeBackendError::new(
                BackendErrorKind::Backend,
                "initial snapshot returned no data",
            );
            let message = backend_error_message(&error);
            queue.push(BridgeEvent::SnapshotError {
                kind: error.kind,
                message: message.clone(),
            });
            queue.push(BridgeEvent::Connection {
                state: ConnectionState::Disconnected,
                reason: Some(message),
            });
        }
        Err(error) => {
            state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
            let message = backend_error_message(&error);
            queue.push(BridgeEvent::SnapshotError {
                kind: error.kind,
                message: message.clone(),
            });
            queue.push(BridgeEvent::Connection {
                state: ConnectionState::Disconnected,
                reason: Some(message),
            });
        }
    }
    wake();

    let mut heartbeat_ticker = if config.heartbeat_ms > 0 {
        let mut ticker = tokio::time::interval(Duration::from_millis(config.heartbeat_ms));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        Some(ticker)
    } else {
        None
    };
    let mut heartbeat_seq = 0u64;
    let mut metric_seq = 0u64;
    let mut worker_traffic_events = 0u64;
    let mut pending: Option<PendingOperation> = None;
    let mut next_deadline: Option<tokio::time::Instant> = None;
    let mut worker_refresh_deadline: Option<tokio::time::Instant> = None;

    loop {
        let deadline_at = next_deadline;
        let deadline_future = async move {
            match deadline_at {
                Some(deadline) => {
                    tokio::time::sleep_until(deadline).await;
                    true
                }
                None => std::future::pending::<bool>().await,
            }
        };
        let worker_refresh_at = worker_refresh_deadline;
        let worker_refresh_future = async move {
            match worker_refresh_at {
                Some(deadline) => {
                    tokio::time::sleep_until(deadline).await;
                    true
                }
                None => std::future::pending::<bool>().await,
            }
        };
        let tick_future = async {
            match heartbeat_ticker.as_mut() {
                Some(ticker) => {
                    ticker.tick().await;
                    true
                }
                None => std::future::pending::<bool>().await,
            }
        };
        let worker_event_future = async {
            match event_rx.as_mut() {
                Some(rx) => rx.recv().await,
                None => std::future::pending::<Option<BridgeBackendEvent>>().await,
            }
        };
        tokio::select! {
            biased;
            _ = &mut cancel_rx => {
                break;
            }
            maybe_command = command_rx.recv() => {
                let Some(command) = maybe_command else { break; };
                match command {
                    BridgeCommand::Refresh | BridgeCommand::ClearTraffic => {
                        let kind = if matches!(command, BridgeCommand::Refresh) {
                            OperationKind::Refresh
                        } else {
                            OperationKind::ClearTraffic
                        };
                        if pending.is_some() {
                            counters.operations_rejected.fetch_add(1, Ordering::SeqCst);
                            let id = counters.operations_started.load(Ordering::SeqCst).saturating_add(1);
                            queue.push(BridgeEvent::Operation {
                                id,
                                kind,
                                outcome: OperationOutcome::Rejected {
                                    reason: RedactedText::from_trusted_safe("已有操作进行中"),
                                },
                            });
                        } else {
                            let id = counters.operations_started.fetch_add(1, Ordering::SeqCst) + 1;
                            let deadline = tokio::time::Instant::now()
                                + Duration::from_millis(config.refresh_delay_ms);
                            pending = Some(PendingOperation { id, kind });
                            next_deadline = Some(deadline);
                        }
                        wake();
                    }
                    BridgeCommand::CancelOperation => {
                        if let Some(operation) = pending.take() {
                            counters.operations_cancelled.fetch_add(1, Ordering::SeqCst);
                            pending_op.store(0, Ordering::SeqCst);
                            next_deadline = None;
                            queue.push(BridgeEvent::Operation {
                                id: operation.id,
                                kind: operation.kind,
                                outcome: OperationOutcome::Cancelled,
                            });
                            wake();
                        }
                    }
                    BridgeCommand::Disconnect => {
                        if let Some(operation) = pending.take() {
                            counters.operations_cancelled.fetch_add(1, Ordering::SeqCst);
                            pending_op.store(0, Ordering::SeqCst);
                            next_deadline = None;
                            queue.push(BridgeEvent::Operation {
                                id: operation.id,
                                kind: operation.kind,
                                outcome: OperationOutcome::Cancelled,
                            });
                        }
                        state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
                        queue.push(BridgeEvent::Connection {
                            state: ConnectionState::Disconnected,
                            reason: Some(RedactedText::from_trusted_safe("用户主动断开连接")),
                        });
                        wake();
                    }
                    BridgeCommand::Reconnect => {
                        if pending.is_none() {
                            let id = counters.operations_started.fetch_add(1, Ordering::SeqCst) + 1;
                            let deadline = tokio::time::Instant::now()
                                + Duration::from_millis(config.reconnect_delay_ms);
                            pending = Some(PendingOperation {
                                id,
                                kind: OperationKind::Reconnect,
                            });
                            next_deadline = Some(deadline);
                            state.store(ConnectionState::Reconnecting as u8, Ordering::SeqCst);
                            queue.push(BridgeEvent::Connection {
                                state: ConnectionState::Reconnecting,
                                reason: None,
                            });
                            counters.reconnects.fetch_add(1, Ordering::SeqCst);
                            wake();
                        }
                    }
                    BridgeCommand::TrafficQuery(traffic_request) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::TrafficQuery(traffic_request.clone()),
                        )
                        .await;
                        let (data, error) = match reply {
                            Ok(BackendReply {
                                traffic: Some(Ok(TrafficBackendReply::Query(data))),
                                ..
                            }) => (Some(*data), None),
                            Ok(BackendReply {
                                traffic: Some(Err(error)),
                                ..
                            }) => (None, Some(TrafficFailure::from_backend(error))),
                            Ok(_) => (
                                None,
                                Some(TrafficFailure::from_message(
                                    BackendErrorKind::Backend,
                                    "unexpected traffic query reply",
                                )),
                            ),
                            Err(error) => (None, Some(TrafficFailure::from_backend(error))),
                        };
                        queue.push(BridgeEvent::TrafficQuery(Box::new(TrafficQueryResponse {
                            request_id: traffic_request.request_id,
                            generation: traffic_request.generation,
                            kind: traffic_request.kind,
                            filter: traffic_request.filter,
                            data,
                            error,
                        })));
                        wake();
                    }
                    BridgeCommand::TrafficDetail(traffic_request) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::TrafficDetail(traffic_request.clone()),
                        )
                        .await;
                        let (detail, error) = match reply {
                            Ok(BackendReply {
                                traffic: Some(Ok(TrafficBackendReply::Detail(detail))),
                                ..
                            }) => (*detail, None),
                            Ok(BackendReply {
                                traffic: Some(Err(error)),
                                ..
                            }) => (None, Some(TrafficFailure::from_backend(error))),
                            Ok(_) => (
                                None,
                                Some(TrafficFailure::from_message(
                                    BackendErrorKind::Backend,
                                    "unexpected traffic detail reply",
                                )),
                            ),
                            Err(error) => (None, Some(TrafficFailure::from_backend(error))),
                        };
                        queue.push(BridgeEvent::TrafficDetail(Box::new(TrafficDetailResponse {
                            request_id: traffic_request.request_id,
                            generation: traffic_request.generation,
                            id: traffic_request.id,
                            detail,
                            error,
                        })));
                        wake();
                    }
                    BridgeCommand::TrafficExport(traffic_request) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::TrafficExport(traffic_request.clone()),
                        )
                        .await;
                        let (result, error) = match reply {
                            Ok(BackendReply {
                                traffic: Some(Ok(TrafficBackendReply::Export(result))),
                                ..
                            }) => (Some(*result), None),
                            Ok(BackendReply {
                                traffic: Some(Err(error)),
                                ..
                            }) => (None, Some(TrafficFailure::from_backend(error))),
                            Ok(_) => (
                                None,
                                Some(TrafficFailure::from_message(
                                    BackendErrorKind::Backend,
                                    "unexpected traffic export reply",
                                )),
                            ),
                            Err(error) => (None, Some(TrafficFailure::from_backend(error))),
                        };
                        queue.push(BridgeEvent::TrafficExport(Box::new(TrafficExportResponse {
                            request_id: traffic_request.request_id,
                            generation: traffic_request.generation,
                            result,
                            error,
                        })));
                        wake();
                    }
                    BridgeCommand::D5Device(request) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::D5Device(request),
                        )
                        .await;
                        let event = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::Device(data))),
                                ..
                            }) => D5BridgeEvent::Device(Box::new(data)),
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => D5BridgeEvent::DeviceError {
                                message: backend_error_message(&error),
                            },
                            Ok(_) => D5BridgeEvent::DeviceError {
                                message: RedactedText::from_trusted_safe(
                                    "unexpected D5 device reply",
                                ),
                            },
                            Err(error) => D5BridgeEvent::DeviceError {
                                message: backend_error_message(&error),
                            },
                        };
                        queue.push(BridgeEvent::D5(Box::new(event)));
                        wake();
                    }
                    BridgeCommand::D5GatewayStatus => {
                        let reply =
                            call_backend(&backend_tx, BackendRequestKind::D5GatewayStatus).await;
                        let event = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::GatewayStatus(Some(status)))),
                                ..
                            }) => D5BridgeEvent::GatewayStatus(D5GatewayStatusEvent::Status(status)),
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::GatewayStatus(None))),
                                ..
                            }) => D5BridgeEvent::GatewayStatus(D5GatewayStatusEvent::Status(
                                Box::new(proxybot_core::empty_gateway_status(
                                    true,
                                    "none",
                                    "unknown",
                                    Some("Gateway status provider is not available".into()),
                                )),
                            )),
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => D5BridgeEvent::GatewayStatus(D5GatewayStatusEvent::Error {
                                message: backend_error_message(&error),
                            }),
                            Ok(_) => D5BridgeEvent::GatewayStatus(D5GatewayStatusEvent::Error {
                                message: RedactedText::from_trusted_safe(
                                    "unexpected D5 gateway status reply",
                                ),
                            }),
                            Err(error) => D5BridgeEvent::GatewayStatus(
                                D5GatewayStatusEvent::Error {
                                    message: backend_error_message(&error),
                                },
                            ),
                        };
                        queue.push(BridgeEvent::D5(Box::new(event)));
                        wake();
                    }
                    BridgeCommand::D5GatewayControl(request) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::D5GatewayControl(request.clone()),
                        )
                        .await;
                        let (outcome, error) = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::GatewayControl(outcome))),
                                ..
                            }) => (Some(outcome), None),
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => (None, Some(backend_error_message(&error))),
                            Ok(_) => (
                                None,
                                Some(RedactedText::from_trusted_safe(
                                    "unexpected D5 gateway control reply",
                                )),
                            ),
                            Err(error) => (None, Some(backend_error_message(&error))),
                        };
                        queue.push(BridgeEvent::D5(Box::new(
                            D5BridgeEvent::GatewayControl(Box::new(
                                D5GatewayControlResponse {
                                    request,
                                    outcome,
                                    error,
                                },
                            )),
                        )));
                        wake();
                    }
                    BridgeCommand::D5GatewayDoctor(transport) => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::D5GatewayDoctor(transport),
                        )
                        .await;
                        let (report, error) = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::GatewayDoctor(report))),
                                ..
                            }) => (Some(*report), None),
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => (None, Some(backend_error_message(&error))),
                            Ok(_) => (
                                None,
                                Some(RedactedText::from_trusted_safe(
                                    "unexpected D5 gateway doctor reply",
                                )),
                            ),
                            Err(error) => (None, Some(backend_error_message(&error))),
                        };
                        queue.push(BridgeEvent::D5(Box::new(
                            D5BridgeEvent::GatewayDoctor(Box::new(D5GatewayDoctorResponse {
                                transport,
                                report,
                                error,
                            })),
                        )));
                        wake();
                    }
                    BridgeCommand::D5Setup => {
                        let reply = call_backend(&backend_tx, BackendRequestKind::D5Setup).await;
                        let event = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::Setup(data))),
                                ..
                            }) => D5BridgeEvent::Setup(data.map(Box::new)),
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => {
                                queue.push(BridgeEvent::D5(Box::new(D5BridgeEvent::Setup(None))));
                                queue.push(BridgeEvent::D5(Box::new(
                                    D5BridgeEvent::SetupError {
                                        message: backend_error_message(&error),
                                    },
                                )));
                                wake();
                                continue;
                            }
                            Ok(_) => D5BridgeEvent::Setup(None),
                            Err(error) => {
                                queue.push(BridgeEvent::D5(Box::new(D5BridgeEvent::Setup(None))));
                                queue.push(BridgeEvent::D5(Box::new(
                                    D5BridgeEvent::SetupError {
                                        message: backend_error_message(&error),
                                    },
                                )));
                                wake();
                                continue;
                            }
                        };
                        queue.push(BridgeEvent::D5(Box::new(event)));
                        wake();
                    }
                    BridgeCommand::D5PeerAdmin { command, confirmed } => {
                        let reply = call_backend(
                            &backend_tx,
                            BackendRequestKind::D5PeerAdmin { command, confirmed },
                        )
                        .await;
                        let event = match reply {
                            Ok(BackendReply {
                                d5: Some(Ok(D5BackendReply::PeerAdmin(response))),
                                ..
                            }) => match response {
                                PeerAdminResponse::Peers(peers) => D5PeerAdminEvent::Peers(peers),
                                PeerAdminResponse::Peer(peer) => D5PeerAdminEvent::Peer(peer),
                                PeerAdminResponse::ServerRotation(rotation) => {
                                    D5PeerAdminEvent::ServerRotation(rotation)
                                }
                                PeerAdminResponse::EndpointHints(hints) => {
                                    D5PeerAdminEvent::EndpointHints(hints)
                                }
                                PeerAdminResponse::Delivery(delivery) => {
                                    let peer: PeerSummary = delivery.peer().clone();
                                    match peer_tx.try_send(delivery) {
                                        Ok(()) => D5PeerAdminEvent::DeliveryReady { peer },
                                        Err(_) => D5PeerAdminEvent::Error {
                                            message: RedactedText::from_trusted_safe(
                                                "one-time peer secret is already pending; clear it first",
                                            ),
                                        },
                                    }
                                }
                            },
                            Ok(BackendReply {
                                d5: Some(Err(error)),
                                ..
                            }) => D5PeerAdminEvent::Error {
                                message: backend_error_message(&error),
                            },
                            Ok(_) => D5PeerAdminEvent::Error {
                                message: RedactedText::from_trusted_safe(
                                    "unexpected D5 peer admin reply",
                                ),
                            },
                            Err(error) => D5PeerAdminEvent::Error {
                                message: backend_error_message(&error),
                            },
                        };
                        queue.push(BridgeEvent::D5(Box::new(
                            D5BridgeEvent::PeerAdmin(event),
                        )));
                        wake();
                    }
                    BridgeCommand::StopService => {
                        match call_backend(&backend_tx, BackendRequestKind::StopService).await {
                            Ok(BackendReply { result: Ok(_), .. }) => {
                                state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
                                queue.push(BridgeEvent::Connection {
                                    state: ConnectionState::Disconnected,
                                    reason: Some(RedactedText::from_trusted_safe("服务已停止")),
                                });
                            }
                            Ok(BackendReply { result: Err(error), .. }) => {
                                let message = backend_error_message(&error);
                                queue.push(BridgeEvent::Connection {
                                    state: ConnectionState::Connected,
                                    reason: Some(RedactedText::new(format!(
                                        "停止服务失败：{message}"
                                    ))),
                                });
                            }
                            Err(error) => {
                                queue.push(BridgeEvent::Connection {
                                    state: ConnectionState::Connected,
                                    reason: Some(RedactedText::new(format!(
                                        "停止服务失败：{}",
                                        backend_error_message(&error)
                                    ))),
                                });
                            }
                        }
                        wake();
                    }
                    BridgeCommand::StressEvents { count } => {
                        for _ in 0..count {
                            metric_seq = metric_seq.wrapping_add(1);
                            queue.push(BridgeEvent::Metrics(BridgeMetrics {
                                seq: metric_seq,
                                traffic_events: worker_traffic_events.max(metric_seq),
                            }));
                        }
                        wake();
                    }
                }
            }
            _ = deadline_future => {
                next_deadline = None;
                if let Some(operation) = pending.take() {
                    pending_op.store(0, Ordering::SeqCst);
                    let request_kind = match operation.kind {
                        OperationKind::Refresh => BackendRequestKind::Refresh,
                        OperationKind::ClearTraffic => BackendRequestKind::Clear,
                        OperationKind::Reconnect => BackendRequestKind::Reconnect,
                    };
                    let (result, events): (
                        Result<AppSnapshot, BridgeBackendError>,
                        Option<mpsc::Receiver<BridgeBackendEvent>>,
                    ) = match call_backend(&backend_tx, request_kind).await {
                        Ok(BackendReply {
                            result: Ok(Some(snapshot)),
                            events,
                            ..
                        }) => (Ok(snapshot), events),
                        Ok(BackendReply {
                            result: Ok(None),
                            ..
                        }) => (
                            Err(BridgeBackendError::new(
                                BackendErrorKind::Backend,
                                "backend returned no snapshot",
                            )),
                            None,
                        ),
                        Ok(BackendReply {
                            result: Err(error),
                            ..
                        }) => (Err(error), None),
                        Err(error) => (Err(error), None),
                    };
                    match result {
                        Ok(snapshot) => {
                            counters.operations_completed.fetch_add(1, Ordering::SeqCst);
                            let message = match operation.kind {
                                OperationKind::Refresh => "快照已刷新",
                                OperationKind::ClearTraffic => "流量已清除",
                                OperationKind::Reconnect => "重连成功",
                            };
                            if operation.kind == OperationKind::Reconnect {
                                adopt_event_stream(&mut event_rx, events);
                                state.store(ConnectionState::Connected as u8, Ordering::SeqCst);
                                queue.push(BridgeEvent::Connection {
                                    state: ConnectionState::Connected,
                                    reason: None,
                                });
                            }
                            queue.push(BridgeEvent::Snapshot(Box::new(snapshot)));
                            queue.push(BridgeEvent::Operation {
                                id: operation.id,
                                kind: operation.kind,
                                outcome: OperationOutcome::Completed {
                                    message: RedactedText::from_trusted_safe(message),
                                },
                            });
                        }
                        Err(error) => {
                            counters.operations_failed.fetch_add(1, Ordering::SeqCst);
                            let redacted = backend_error_message(&error);
                            if operation.kind == OperationKind::Reconnect {
                                state.store(ConnectionState::Disconnected as u8, Ordering::SeqCst);
                                queue.push(BridgeEvent::Connection {
                                    state: ConnectionState::Disconnected,
                                    reason: Some(RedactedText::new(format!(
                                        "重连失败：{redacted}"
                                    ))),
                                });
                            }
                            queue.push(BridgeEvent::Operation {
                                id: operation.id,
                                kind: operation.kind,
                                outcome: OperationOutcome::Failed { message: redacted },
                            });
                        }
                    }
                    wake();
                }
            }
            _ = worker_refresh_future => {
                worker_refresh_deadline = None;
                if pending.is_some() {
                    worker_refresh_deadline = Some(
                        tokio::time::Instant::now()
                            + Duration::from_millis(config.worker_event_refresh_ms.max(1)),
                    );
                } else if state.load(Ordering::SeqCst) == ConnectionState::Connected as u8 {
                    match call_backend(&backend_tx, BackendRequestKind::Refresh).await {
                        Ok(BackendReply { result: Ok(Some(snapshot)), .. }) => {
                            queue.push(BridgeEvent::Snapshot(Box::new(snapshot)));
                        }
                        Ok(BackendReply { result: Err(error), .. }) => {
                            let message = backend_error_message(&error);
                            queue.push(BridgeEvent::SnapshotError {
                                kind: error.kind,
                                message,
                            });
                        }
                        Ok(BackendReply { result: Ok(None), .. }) => {}
                        Err(error) => {
                            let message = backend_error_message(&error);
                            queue.push(BridgeEvent::SnapshotError {
                                kind: error.kind,
                                message,
                            });
                        }
                    }
                    wake();
                }
            }
            _ = tick_future => {
                if state.load(Ordering::SeqCst) == ConnectionState::Connected as u8 {
                    heartbeat_seq = heartbeat_seq.wrapping_add(1);
                    queue.push(BridgeEvent::Heartbeat { seq: heartbeat_seq });
                    wake();
                }
            }
            maybe_event = worker_event_future => {
                match maybe_event {
                    Some(event) => {
                        match event {
                            BridgeBackendEvent::Traffic { row } => {
                                metric_seq = metric_seq.wrapping_add(1);
                                worker_traffic_events = worker_traffic_events.wrapping_add(1);
                                queue.push(BridgeEvent::Metrics(BridgeMetrics {
                                    seq: metric_seq,
                                    traffic_events: worker_traffic_events,
                                }));
                                queue.push(BridgeEvent::TrafficLive(
                                    TrafficLiveBatch::single(*row),
                                ));
                            }
                            BridgeBackendEvent::Ws => {
                                metric_seq = metric_seq.wrapping_add(1);
                                worker_traffic_events = worker_traffic_events.wrapping_add(1);
                                queue.push(BridgeEvent::Metrics(BridgeMetrics {
                                    seq: metric_seq,
                                    traffic_events: worker_traffic_events,
                                }));
                            }
                            BridgeBackendEvent::Lagged { skipped } => {
                                let skipped = skipped.max(1);
                                metric_seq = metric_seq.wrapping_add(skipped);
                                worker_traffic_events = worker_traffic_events.wrapping_add(skipped);
                                queue.push(BridgeEvent::Metrics(BridgeMetrics {
                                    seq: metric_seq,
                                    traffic_events: worker_traffic_events,
                                }));
                                queue.push(BridgeEvent::TrafficLive(
                                    TrafficLiveBatch::lagged(skipped),
                                ));
                            }
                        }
                        wake();
                    }
                    None => {
                        event_rx = None;
                    }
                }
            }
        }
    }
    if let Some(operation) = pending.take() {
        counters.operations_cancelled.fetch_add(1, Ordering::SeqCst);
        pending_op.store(0, Ordering::SeqCst);
        queue.push(BridgeEvent::Operation {
            id: operation.id,
            kind: operation.kind,
            outcome: OperationOutcome::Cancelled,
        });
    }
    // Drop the event receiver first so a forwarder blocked on send can exit,
    // then explicitly stop/join the backend worker (engine/runtime/lease guard)
    // before reporting tasks_stopped.
    drop(event_rx.take());
    let _ = call_backend(&backend_tx, BackendRequestKind::Shutdown).await;
    let _ = tokio::task::spawn_blocking(move || {
        let _ = backend_thread.join();
    })
    .await;
    state.store(ConnectionState::Closed as u8, Ordering::SeqCst);
    queue.close();
    counters.tasks_stopped.store(true, Ordering::SeqCst);
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_queue_coalesces_high_frequency_and_counts_peak_backpressure() {
        let counters = Arc::new(BridgeCounters::default());
        let queue = BridgeQueue::new(4, counters.clone());
        for seq in 1..=10_000u64 {
            queue.push(BridgeEvent::Metrics(BridgeMetrics {
                seq,
                traffic_events: seq,
            }));
        }
        assert_eq!(queue.len(), 1, "all metric events coalesce into one slot");
        let stats = counters.snapshot(queue.len());
        assert_eq!(stats.produced, 10_000);
        assert_eq!(stats.coalesced, 9_999);
        assert_eq!(stats.enqueued, 1);
        assert_eq!(stats.peak_queue, 1);
        assert_eq!(stats.dropped_full, 0);

        for seq in 1..=10u64 {
            queue.push(BridgeEvent::Heartbeat { seq });
        }
        let stats = counters.snapshot(queue.len());
        assert_eq!(stats.peak_queue, 4, "queue never exceeds capacity");
        assert_eq!(stats.queue_len, 4);
        assert_eq!(stats.dropped_full, 7, "non-coalescible overflow is counted");
        let drained = queue.drain(BRIDGE_POLL_BATCH);
        assert_eq!(drained.len(), BRIDGE_POLL_BATCH);
        assert_eq!(
            counters.received.load(Ordering::SeqCst),
            BRIDGE_POLL_BATCH as u64
        );
        let drained_rest = queue.drain(64);
        assert!(drained_rest.len() <= 64);
        assert!(queue.is_empty());
    }

    #[test]
    fn queue_closed_rejects_later_events() {
        let counters = Arc::new(BridgeCounters::default());
        let queue = BridgeQueue::new(2, counters.clone());
        queue.push(BridgeEvent::Heartbeat { seq: 1 });
        queue.close();
        assert_eq!(
            queue.push(BridgeEvent::Heartbeat { seq: 2 }),
            PushOutcome::Closed
        );
        assert_eq!(counters.dropped_full.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn snapshot_coalesces_and_replaces_older_snapshot() {
        let counters = Arc::new(BridgeCounters::default());
        let queue = BridgeQueue::new(3, counters.clone());
        let mut first = AppSnapshot::empty_loading_placeholder();
        first.revision = 1;
        let mut second = first.clone();
        second.revision = 2;
        queue.push(BridgeEvent::Snapshot(Box::new(first)));
        queue.push(BridgeEvent::Snapshot(Box::new(second)));
        assert_eq!(queue.len(), 1);
        assert_eq!(counters.coalesced.load(Ordering::SeqCst), 1);
        let drained = queue.drain(4);
        match &drained[0] {
            BridgeEvent::Snapshot(snapshot) => assert_eq!(snapshot.revision, 2),
            other => panic!("expected snapshot, got {other:?}"),
        }
    }
}
