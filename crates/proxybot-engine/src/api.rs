//! Typed engine API: commands/queries/events, synchronous adapter calls and a
//! supervised worker thread with bounded admission and cancel / shutdown / join.
//!
//! The worker owns the SQLite connection and serializes mutations/queries.
//! `Engine` handles may be shared behind an `Arc` (see the Lite adapter) and
//! every call crosses the typed boundary below; domain failures are mapped to
//! `proxybot_core::CoreError` so adapters can branch on `CoreErrorKind`.
//!
//! Admission policy is **reject, never block**: the worker queue has a fixed
//! capacity (`EngineConfig::request_capacity`) and callers use non-blocking
//! `try_send`. When the queue is full the operation fails immediately with
//! `CoreError::Busy { capacity }` (kind `Unavailable`) and captures are dropped
//! rather than accumulating unbounded memory. Cancellation/shutdown state is an
//! atomic checked before and after admission, and control wake-ups never wait
//! on a full queue, so a full queue cannot delay cancel/close.

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use proxybot_core::{
    Command, CommandResult, CoreError, DeleteDeviceResponse, EventEnvelope, ListFilter, PageCursor,
    Query, QueryResponse, RequestDetail, RequestPage, RequestSummary, SetupInfo, SourceGroups,
    DEFAULT_REQUEST_PAGE_LIMIT,
};
use tokio::sync::broadcast;

use crate::device_registry::{DeviceRegistry, PeerObservation, VerifiedPeer};
use crate::store::{Captured, HarMetadata, Store, WsFrameInput};

const ACTIVE: u8 = 0;
const CANCELLED: u8 = 1;
const CLOSED: u8 = 2;

const DEFAULT_EVENT_CAPACITY: usize = 512;
/// Default bounded worker-request queue capacity. Configurable through
/// [`EngineConfig::with_request_capacity`].
pub const DEFAULT_REQUEST_CAPACITY: usize = 1024;

type ReplySender<T> = mpsc::SyncSender<Result<T, CoreError>>;

/// Runtime configuration supplied by the Lite adapter (or future frontend).
#[derive(Clone)]
pub struct EngineConfig {
    /// Lite binary package version used in HAR creator metadata.
    pub app_version: String,
    /// `GET /api/setup` response; `Query::Setup` returns `Unsupported` if unset.
    pub setup: Option<SetupInfo>,
    /// Provider for `GET /api/gateway/status`; the engine does not read
    /// platform gateway files itself.
    pub gateway_status: Option<Arc<dyn Fn() -> proxybot_core::GatewayUiStatus + Send + Sync>>,
    /// Broadcast event ring capacity (Lite default 512).
    pub event_capacity: usize,
    /// Bounded worker request queue capacity (minimum 1). When full, callers
    /// receive `CoreError::Busy { capacity }` without blocking.
    pub request_capacity: usize,
}

impl EngineConfig {
    pub fn new(app_version: impl Into<String>) -> Self {
        Self {
            app_version: app_version.into(),
            setup: None,
            gateway_status: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
            request_capacity: DEFAULT_REQUEST_CAPACITY,
        }
    }

    pub fn with_setup(mut self, setup: SetupInfo) -> Self {
        self.setup = Some(setup);
        self
    }

    pub fn with_gateway_status(
        mut self,
        provider: Arc<dyn Fn() -> proxybot_core::GatewayUiStatus + Send + Sync>,
    ) -> Self {
        self.gateway_status = Some(provider);
        self
    }

    pub fn with_event_capacity(mut self, capacity: usize) -> Self {
        self.event_capacity = capacity.max(1);
        self
    }

    pub fn with_request_capacity(mut self, capacity: usize) -> Self {
        self.request_capacity = capacity.max(1);
        self
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self::new(env!("CARGO_PKG_VERSION"))
    }
}

impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineConfig")
            .field("app_version", &self.app_version)
            .field("has_setup", &self.setup.is_some())
            .field("has_gateway_status", &self.gateway_status.is_some())
            .field("event_capacity", &self.event_capacity)
            .field("request_capacity", &self.request_capacity)
            .finish()
    }
}

fn decrement_usize(counter: &AtomicUsize) {
    let mut current = counter.load(Ordering::SeqCst);
    loop {
        if current == 0 {
            return;
        }
        match counter.compare_exchange_weak(
            current,
            current - 1,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => return,
            Err(observed) => current = observed,
        }
    }
}

/// Point-in-time bounded-admission metrics for diagnostics and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EngineMetricsSnapshot {
    pub request_capacity: usize,
    /// Requests currently waiting in the bounded queue.
    pub queued: usize,
    /// Request currently being handled by the worker (0 or 1).
    pub in_flight: usize,
    /// High-water mark of queued requests since engine open.
    pub peak_queued: usize,
    /// Requests admitted to the queue (including later aborted/cancelled ones).
    pub accepted_total: u64,
    /// Requests processed by the worker.
    pub completed_total: u64,
    /// Queued/in-flight requests rejected because of cancel/close.
    pub aborted_total: u64,
    /// Admissions rejected immediately because the queue was full.
    pub rejected_busy_total: u64,
    /// Calls rejected before admission because the engine was cancelled/closed.
    pub rejected_unavailable_total: u64,
}

#[derive(Debug)]
pub struct EngineMetrics {
    capacity: usize,
    queued: AtomicUsize,
    in_flight: AtomicUsize,
    peak_queued: AtomicUsize,
    accepted_total: AtomicU64,
    completed_total: AtomicU64,
    aborted_total: AtomicU64,
    rejected_busy_total: AtomicU64,
    rejected_unavailable_total: AtomicU64,
}

impl EngineMetrics {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            queued: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            peak_queued: AtomicUsize::new(0),
            accepted_total: AtomicU64::new(0),
            completed_total: AtomicU64::new(0),
            aborted_total: AtomicU64::new(0),
            rejected_busy_total: AtomicU64::new(0),
            rejected_unavailable_total: AtomicU64::new(0),
        }
    }

    fn capacity(&self) -> usize {
        self.capacity
    }

    /// Reserve a queue slot before `try_send` so the worker cannot decrement
    /// before the producer increments. Call [`Self::release_reservation`] when
    /// `try_send` fails.
    fn reserve_slot(&self) {
        let queued = self.queued.fetch_add(1, Ordering::SeqCst) + 1;
        // A reservation above capacity belongs to a rejected `try_send`; do
        // not let transient over-capacity attempts inflate the admitted peak.
        if queued > self.capacity {
            return;
        }
        let mut peak = self.peak_queued.load(Ordering::Relaxed);
        while queued > peak {
            match self.peak_queued.compare_exchange_weak(
                peak,
                queued,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => peak = observed,
            }
        }
    }

    fn release_reservation(&self) {
        decrement_usize(&self.queued);
    }

    fn accepted(&self) {
        self.accepted_total.fetch_add(1, Ordering::Relaxed);
    }

    fn worker_started(&self) {
        decrement_usize(&self.queued);
        self.in_flight.fetch_add(1, Ordering::SeqCst);
    }

    fn worker_finished(&self) {
        decrement_usize(&self.in_flight);
        self.completed_total.fetch_add(1, Ordering::Relaxed);
    }

    fn worker_aborted(&self) {
        decrement_usize(&self.in_flight);
        self.aborted_total.fetch_add(1, Ordering::Relaxed);
    }

    fn queued_aborted(&self) {
        decrement_usize(&self.queued);
        self.aborted_total.fetch_add(1, Ordering::Relaxed);
    }

    fn rejected_busy(&self) {
        self.rejected_busy_total.fetch_add(1, Ordering::Relaxed);
    }

    fn rejected_unavailable(&self) {
        self.rejected_unavailable_total
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> EngineMetricsSnapshot {
        EngineMetricsSnapshot {
            request_capacity: self.capacity,
            queued: self.queued.load(Ordering::SeqCst),
            in_flight: self.in_flight.load(Ordering::SeqCst),
            peak_queued: self.peak_queued.load(Ordering::Relaxed),
            accepted_total: self.accepted_total.load(Ordering::Relaxed),
            completed_total: self.completed_total.load(Ordering::Relaxed),
            aborted_total: self.aborted_total.load(Ordering::Relaxed),
            rejected_busy_total: self.rejected_busy_total.load(Ordering::Relaxed),
            rejected_unavailable_total: self.rejected_unavailable_total.load(Ordering::Relaxed),
        }
    }
}

enum WorkerRequest {
    Query {
        query: Query,
        reply: ReplySender<QueryResponse>,
    },
    Execute {
        command: Command,
        reply: ReplySender<CommandResult>,
    },
    RecordCaptured {
        captured: Box<Captured>,
        reply: ReplySender<RequestSummary>,
    },
    RecordWsFrame {
        frame: WsFrameInput,
        reply: ReplySender<()>,
    },
    RecordTlsAttempt {
        ts_ms: i64,
        host: String,
        client_ip: Option<String>,
        passthrough: bool,
        reply: ReplySender<()>,
    },
    UpdateResponseBody {
        id: i64,
        bytes: Vec<u8>,
        truncated: bool,
        headers: Vec<(String, String)>,
        reply: ReplySender<()>,
    },
    ObserveVerified {
        observation: PeerObservation,
        now_ms: i64,
        reply: ReplySender<proxybot_core::DeviceResolution>,
    },
    #[cfg(test)]
    TestBlock {
        started: ReplySender<()>,
        release: Arc<(Mutex<bool>, std::sync::Condvar)>,
    },
    Control,
}

impl WorkerRequest {
    fn is_control(&self) -> bool {
        matches!(self, WorkerRequest::Control)
    }
}

struct Lifecycle {
    state: AtomicU8,
}

impl Lifecycle {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(ACTIVE),
        }
    }

    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    fn rejected_error(&self) -> Option<CoreError> {
        match self.state() {
            CANCELLED => Some(CoreError::Cancelled),
            CLOSED => Some(CoreError::Closed),
            _ => None,
        }
    }
}

fn internal(message: impl Into<String>) -> CoreError {
    CoreError::Internal {
        message: message.into(),
    }
}

fn map_anyhow(error: anyhow::Error) -> CoreError {
    match error.downcast::<CoreError>() {
        Ok(core) => core,
        Err(error) => internal(format!("{error:#}")),
    }
}

/// Shared runtime handle. Cheap to put in `Arc`; not `Clone` because dropping
/// the last handle stops and joins the supervised worker thread.
pub struct Engine {
    tx: Mutex<mpsc::SyncSender<WorkerRequest>>,
    events: broadcast::Sender<EventEnvelope>,
    lifecycle: Arc<Lifecycle>,
    join: Mutex<Option<JoinHandle<()>>>,
    metrics: Arc<EngineMetrics>,
    /// Same connection as the worker; used only for streaming HAR export
    /// because the `Write` sink is borrowed and cannot cross the worker queue.
    store_handle: Store,
}

impl Engine {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        Self::open_with_config(path, EngineConfig::default())
    }

    pub fn open_with_config(path: &Path, config: EngineConfig) -> Result<Self, CoreError> {
        let store = Store::open_with_version(path, &config.app_version).map_err(map_anyhow)?;
        let store_handle = store.clone();
        let request_capacity = config.request_capacity.max(1);
        let (tx, rx) = mpsc::sync_channel(request_capacity);
        let (events, _) = broadcast::channel(config.event_capacity.max(1));
        let lifecycle = Arc::new(Lifecycle::new());
        let metrics = Arc::new(EngineMetrics::new(request_capacity));
        let worker_lifecycle = lifecycle.clone();
        let worker_events = events.clone();
        let worker_metrics = metrics.clone();
        let handle = thread::Builder::new()
            .name("proxybot-engine".into())
            .spawn(move || {
                worker_main(
                    store,
                    rx,
                    worker_events,
                    config,
                    worker_lifecycle,
                    worker_metrics,
                )
            })
            .map_err(|error| internal(format!("spawn engine worker: {error}")))?;
        Ok(Self {
            tx: Mutex::new(tx),
            events,
            lifecycle,
            join: Mutex::new(Some(handle)),
            metrics,
            store_handle,
        })
    }

    /// Current bounded-admission / queue metrics snapshot.
    pub fn metrics(&self) -> EngineMetricsSnapshot {
        self.metrics.snapshot()
    }

    /// Typed read query. Mirrors the core contract and returns `CoreError`.
    pub fn query(&self, query: Query) -> Result<QueryResponse, CoreError> {
        self.send_request(|reply| WorkerRequest::Query { query, reply })
    }

    /// Typed write command (clear captures, rename/revoke/delete device).
    pub fn execute(&self, command: Command) -> Result<CommandResult, CoreError> {
        self.send_request(|reply| WorkerRequest::Execute { command, reply })
    }

    /// Typed event stream (`request` rows and `ws` notifications). Events carry
    /// metadata only: no headers, bodies or secrets.
    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.events.subscribe()
    }

    /// Capture path: persist a request and broadcast the typed request event.
    pub fn record_request(&self, captured: &Captured) -> Result<RequestSummary, CoreError> {
        let captured = Box::new(captured.clone());
        self.send_request(|reply| WorkerRequest::RecordCaptured { captured, reply })
    }

    /// Capture path: persist a WebSocket frame and broadcast `ws` event.
    pub fn record_ws_frame(&self, frame: &WsFrameInput) -> Result<(), CoreError> {
        let frame = frame.clone();
        self.send_request(|reply| WorkerRequest::RecordWsFrame { frame, reply })
    }

    pub fn record_tls_attempt(
        &self,
        ts_ms: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<(), CoreError> {
        let host = host.to_string();
        let client_ip = client_ip.map(str::to_string);
        self.send_request(|reply| WorkerRequest::RecordTlsAttempt {
            ts_ms,
            host,
            client_ip,
            passthrough,
            reply,
        })
    }

    pub fn update_response_body(
        &self,
        id: i64,
        bytes: &[u8],
        truncated: bool,
        headers: &[(String, String)],
    ) -> Result<(), CoreError> {
        let bytes = bytes.to_vec();
        let headers = headers.to_vec();
        self.send_request(|reply| WorkerRequest::UpdateResponseBody {
            id,
            bytes,
            truncated,
            headers,
            reply,
        })
    }

    /// Adapter-independent device admission; the Lite adapter implements
    /// `VerifiedPeer` for its authenticated handoff type.
    pub fn observe_verified(
        &self,
        verified: &impl VerifiedPeer,
        now_ms: i64,
    ) -> Result<proxybot_core::DeviceResolution, CoreError> {
        let observation = verified.observation();
        self.send_request(|reply| WorkerRequest::ObserveVerified {
            observation,
            now_ms,
            reply,
        })
    }

    /// Shared handle for compatibility diagnostics/tests. Production Web and
    /// capture paths use the typed query/command/observe API above; this handle
    /// still touches the same SQLite connection and identity rules.
    pub fn device_registry(&self) -> DeviceRegistry {
        self.store_handle.device_registry()
    }

    /// Lite adapter compatibility aliases (parity harness / sync tests); all
    /// delegate to the same typed worker operations above.
    #[allow(dead_code)]
    pub fn insert(&self, captured: &Captured) -> Result<RequestSummary, CoreError> {
        self.record_request(captured)
    }

    #[allow(dead_code)]
    pub fn list_page(
        &self,
        filter: &ListFilter,
        limit: usize,
        cursor: Option<PageCursor>,
    ) -> Result<RequestPage, CoreError> {
        match self.query(Query::ListRequests {
            filter: filter.clone(),
            limit,
            cursor,
        })? {
            QueryResponse::Requests(page) => Ok(page),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    #[allow(dead_code)]
    pub fn detail(&self, id: i64) -> Result<Option<RequestDetail>, CoreError> {
        match self.query(Query::RequestDetail { id })? {
            QueryResponse::Request(detail) => Ok(detail),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    #[allow(dead_code)]
    pub fn sources(&self) -> Result<SourceGroups, CoreError> {
        match self.query(Query::Sources)? {
            QueryResponse::Sources(groups) => Ok(groups),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    #[allow(dead_code)]
    pub fn insert_ws_frame(&self, frame: &WsFrameInput) -> Result<(), CoreError> {
        self.record_ws_frame(frame)
    }

    #[allow(dead_code)]
    pub fn ws_hosts(&self) -> Result<Vec<proxybot_core::WsHost>, CoreError> {
        match self.query(Query::WsHosts)? {
            QueryResponse::WsHosts(hosts) => Ok(hosts),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    #[allow(dead_code)]
    pub fn ws_frames(
        &self,
        host: &str,
        limit: usize,
    ) -> Result<Vec<proxybot_core::WsFrameRecord>, CoreError> {
        match self.query(Query::WsFrames {
            host: host.to_string(),
            limit,
        })? {
            QueryResponse::WsFrames(frames) => Ok(frames),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    #[allow(dead_code)]
    pub fn insert_tls_attempt(
        &self,
        ts_ms: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<(), CoreError> {
        self.record_tls_attempt(ts_ms, host, client_ip, passthrough)
    }

    #[allow(dead_code)]
    pub fn tls_hosts(&self) -> Result<Vec<proxybot_core::TlsHost>, CoreError> {
        match self.query(Query::TlsHosts)? {
            QueryResponse::TlsHosts(hosts) => Ok(hosts),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    /// Compatibility read used by Lite's sync diagnostics/tests.
    pub fn list(&self, filter: &ListFilter) -> Result<Vec<RequestSummary>, CoreError> {
        match self.query(Query::ListRequests {
            filter: filter.clone(),
            limit: DEFAULT_REQUEST_PAGE_LIMIT,
            cursor: None,
        })? {
            QueryResponse::Requests(page) => Ok(page.items),
            _ => Err(internal("engine returned an unexpected query response")),
        }
    }

    /// Streaming HAR export keeps the borrowed writer on the caller thread and
    /// only touches the shared SQLite connection under its mutex.
    pub fn write_har<W: Write + ?Sized>(
        &self,
        filter: &ListFilter,
        limit: Option<usize>,
        writer: &mut W,
    ) -> Result<HarMetadata, CoreError> {
        if let Some(error) = self.lifecycle.rejected_error() {
            return Err(error);
        }
        self.store_handle
            .write_har(filter, limit, writer)
            .map_err(map_anyhow)
    }

    pub fn har_summary(
        &self,
        filter: &ListFilter,
        limit: Option<usize>,
    ) -> Result<HarMetadata, CoreError> {
        if let Some(error) = self.lifecycle.rejected_error() {
            return Err(error);
        }
        self.store_handle
            .har_summary(filter, limit)
            .map_err(map_anyhow)
    }

    /// Cooperative cancellation: reject queued/future work with
    /// `CoreError::Cancelled` and stop the worker after the current operation.
    pub fn cancel(&self) -> Result<(), CoreError> {
        let _ = self.lifecycle.state.compare_exchange(
            ACTIVE,
            CANCELLED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.send_control();
        Ok(())
    }

    /// Close the engine: reject queued/future work with `CoreError::Closed`
    /// and stop the worker after the current operation.
    pub fn shutdown(&self) -> Result<(), CoreError> {
        self.lifecycle.state.store(CLOSED, Ordering::Release);
        self.send_control();
        Ok(())
    }

    /// Stop (if still active) and wait for the worker thread to exit.
    pub fn join(&self) -> Result<(), CoreError> {
        if self.lifecycle.state() == ACTIVE {
            self.shutdown()?;
        } else {
            self.send_control();
        }
        let handle = self
            .join
            .lock()
            .map_err(|_| internal("engine join lock poisoned"))?
            .take();
        if let Some(handle) = handle {
            handle
                .join()
                .map_err(|_| internal("engine worker thread panicked"))?;
        }
        Ok(())
    }

    /// Wake the worker without ever blocking on a full request queue. The
    /// lifecycle atomic is the authoritative stop signal and the worker checks
    /// it after each operation and on its 50 ms idle timeout, so a dropped
    /// control wake-up cannot delay cancel/close.
    fn send_control(&self) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.try_send(WorkerRequest::Control);
        }
    }

    fn send_request<T>(
        &self,
        build: impl FnOnce(ReplySender<T>) -> WorkerRequest,
    ) -> Result<T, CoreError> {
        if let Some(error) = self.lifecycle.rejected_error() {
            self.metrics.rejected_unavailable();
            return Err(error);
        }
        // One bounded reply slot; never an unbounded reply channel.
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let request = build(reply_tx);
        // Hold the sender lock only for the non-blocking try_send so a full
        // queue rejects immediately and never blocks cancellation/drop paths.
        let admission = {
            let tx = self
                .tx
                .lock()
                .map_err(|_| internal("engine request lock poisoned"))?;
            self.metrics.reserve_slot();
            match tx.try_send(request) {
                Ok(()) => {
                    self.metrics.accepted();
                    Ok(())
                }
                Err(mpsc::TrySendError::Full(_)) => {
                    self.metrics.release_reservation();
                    self.metrics.rejected_busy();
                    Err(CoreError::Busy {
                        capacity: self.metrics.capacity(),
                    })
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.metrics.release_reservation();
                    let error = self.lifecycle.rejected_error().unwrap_or(CoreError::Closed);
                    self.metrics.rejected_unavailable();
                    Err(error)
                }
            }
        };
        admission?;
        match reply_rx.recv() {
            Ok(result) => result,
            Err(_) => Err(self.lifecycle.rejected_error().unwrap_or(CoreError::Closed)),
        }
    }

    #[cfg(test)]
    fn test_block(&self, release: Arc<(Mutex<bool>, std::sync::Condvar)>) -> Result<(), CoreError> {
        self.send_request(|reply| WorkerRequest::TestBlock {
            started: reply,
            release,
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if self.lifecycle.state() == ACTIVE {
            let _ = self.shutdown();
        } else {
            self.send_control();
        }
        if let Ok(mut guard) = self.join.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn worker_main(
    store: Store,
    rx: mpsc::Receiver<WorkerRequest>,
    events: broadcast::Sender<EventEnvelope>,
    config: EngineConfig,
    lifecycle: Arc<Lifecycle>,
    metrics: Arc<EngineMetrics>,
) {
    loop {
        if lifecycle.state() != ACTIVE {
            break;
        }
        let request = match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(request) => request,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if request.is_control() {
            if lifecycle.state() != ACTIVE {
                break;
            }
            continue;
        }
        metrics.worker_started();
        if let Some(error) = lifecycle.rejected_error() {
            metrics.worker_aborted();
            reject_request(request, error);
            break;
        }
        handle_request(&store, &events, &config, request);
        metrics.worker_finished();
    }
    // Explicitly reject queued work on cancel/close (rather than silently
    // dropping reply channels) and account for it in metrics.
    let error = lifecycle.rejected_error().unwrap_or(CoreError::Closed);
    while let Ok(request) = rx.try_recv() {
        if request.is_control() {
            continue;
        }
        metrics.queued_aborted();
        reject_request(request, error.clone());
    }
}

fn reject_request(request: WorkerRequest, error: CoreError) {
    match request {
        WorkerRequest::Query { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::Execute { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::RecordCaptured { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::RecordWsFrame { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::RecordTlsAttempt { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::UpdateResponseBody { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::ObserveVerified { reply, .. } => {
            let _ = reply.try_send(Err(error));
        }
        #[cfg(test)]
        WorkerRequest::TestBlock { started, .. } => {
            let _ = started.try_send(Err(error));
        }
        WorkerRequest::Control => {}
    }
}

fn handle_request(
    store: &Store,
    events: &broadcast::Sender<EventEnvelope>,
    config: &EngineConfig,
    request: WorkerRequest,
) {
    match request {
        WorkerRequest::Query { query, reply } => {
            let _ = reply.send(handle_query(store, config, query));
        }
        WorkerRequest::Execute { command, reply } => {
            let _ = reply.send(handle_command(store, command));
        }
        WorkerRequest::RecordCaptured { captured, reply } => {
            let result = store.insert(&captured).map_err(map_anyhow);
            if let Ok(summary) = &result {
                let _ = events.send(EventEnvelope::Request {
                    request: Box::new(summary.clone()),
                });
            }
            let _ = reply.send(result);
        }
        WorkerRequest::RecordWsFrame { frame, reply } => {
            let result = store.insert_ws_frame(&frame).map_err(map_anyhow);
            if result.is_ok() {
                let _ = events.send(EventEnvelope::Ws {
                    host: frame.host.clone(),
                });
            }
            let _ = reply.send(result);
        }
        WorkerRequest::RecordTlsAttempt {
            ts_ms,
            host,
            client_ip,
            passthrough,
            reply,
        } => {
            let result = store
                .insert_tls_attempt(ts_ms, &host, client_ip.as_deref(), passthrough)
                .map_err(map_anyhow);
            let _ = reply.send(result);
        }
        WorkerRequest::UpdateResponseBody {
            id,
            bytes,
            truncated,
            headers,
            reply,
        } => {
            let result = store
                .update_response_body(id, &bytes, truncated, &headers)
                .map_err(map_anyhow);
            let _ = reply.send(result);
        }
        WorkerRequest::ObserveVerified {
            observation,
            now_ms,
            reply,
        } => {
            let registry = store.device_registry();
            let _ = reply.send(registry.observe_observation(&observation, now_ms));
        }
        #[cfg(test)]
        WorkerRequest::TestBlock { started, release } => {
            let _ = started.send(Ok(()));
            let (lock, condvar) = &*release;
            let mut released = lock.lock().expect("test block mutex poisoned");
            while !*released {
                released = condvar.wait(released).expect("test block condvar poisoned");
            }
        }
        WorkerRequest::Control => {}
    }
}

fn handle_query(
    store: &Store,
    config: &EngineConfig,
    query: Query,
) -> Result<QueryResponse, CoreError> {
    match query {
        Query::Setup => config
            .setup
            .clone()
            .map(QueryResponse::Setup)
            .ok_or_else(|| CoreError::Unsupported {
                feature: "setup".into(),
            }),
        Query::ListRequests {
            filter,
            limit,
            cursor,
        } => store
            .list_page(&filter, limit, cursor)
            .map(QueryResponse::Requests)
            .map_err(map_anyhow),
        Query::RequestDetail { id } => store
            .detail(id)
            .map(QueryResponse::Request)
            .map_err(map_anyhow),
        Query::Sources => store
            .sources()
            .map(QueryResponse::Sources)
            .map_err(map_anyhow),
        Query::ListDevices => store
            .device_registry()
            .list_devices()
            .map(QueryResponse::Devices),
        Query::Device { device_id } => store
            .device_registry()
            .get_device(&device_id)
            .map(QueryResponse::Device),
        Query::GatewayStatus => config
            .gateway_status
            .as_ref()
            .map(|provider| QueryResponse::GatewayStatus(provider()))
            .ok_or_else(|| CoreError::Unsupported {
                feature: "gateway_status".into(),
            }),
        Query::WsHosts => store
            .ws_hosts()
            .map(QueryResponse::WsHosts)
            .map_err(map_anyhow),
        Query::WsFrames { host, limit } => {
            if host.is_empty() {
                Ok(QueryResponse::WsFrames(Vec::new()))
            } else {
                let limit = proxybot_core::ws_frame_limit(Some(limit));
                store
                    .ws_frames(&host, limit)
                    .map(QueryResponse::WsFrames)
                    .map_err(map_anyhow)
            }
        }
        Query::TlsHosts => store
            .tls_hosts()
            .map(QueryResponse::TlsHosts)
            .map_err(map_anyhow),
    }
}

fn handle_command(store: &Store, command: Command) -> Result<CommandResult, CoreError> {
    match command {
        Command::ClearCaptures => {
            store.clear().map_err(map_anyhow)?;
            Ok(CommandResult::CapturesCleared)
        }
        Command::RenameDevice {
            device_id,
            display_name,
            notes,
        } => store
            .device_registry()
            .rename_device(&device_id, &display_name, notes.as_deref())
            .map(|record| CommandResult::Device(Box::new(record))),
        Command::RevokeDevice { device_id } => store
            .device_registry()
            .revoke_device(&device_id)
            .map(|record| CommandResult::Device(Box::new(record))),
        Command::DeleteDevice { device_id } => {
            let deleted = store.device_registry().delete_device(&device_id)?;
            if deleted {
                Ok(CommandResult::DeviceDeleted(DeleteDeviceResponse {
                    deleted: true,
                    device_id,
                }))
            } else {
                Err(CoreError::DeviceNotFound { device_id })
            }
        }
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDb {
        path: std::path::PathBuf,
    }

    impl TempDb {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-engine-admission-{name}-{}-{}.sqlite",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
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

    type Gate = Arc<(Mutex<bool>, Condvar)>;

    fn gate() -> Gate {
        Arc::new((Mutex::new(false), Condvar::new()))
    }

    fn release(gate: &Gate) {
        let (lock, condvar) = &**gate;
        *lock.lock().unwrap() = true;
        condvar.notify_all();
    }

    fn spawn_block(engine: &Arc<Engine>, gate: &Gate) -> thread::JoinHandle<Result<(), CoreError>> {
        let engine = engine.clone();
        let gate = gate.clone();
        thread::spawn(move || engine.test_block(gate))
    }

    fn wait_for<F: Fn(EngineMetricsSnapshot) -> bool>(
        engine: &Engine,
        label: &str,
        predicate: F,
    ) -> EngineMetricsSnapshot {
        for _ in 0..500 {
            let snapshot = engine.metrics();
            if predicate(snapshot) {
                return snapshot;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!(
            "timed out waiting for {label}; metrics={:?}",
            engine.metrics()
        );
    }

    fn open(name: &str, capacity: usize) -> (TempDb, Arc<Engine>) {
        let db = TempDb::new(name);
        let engine = Engine::open_with_config(
            &db.path,
            EngineConfig::new("test").with_request_capacity(capacity),
        )
        .unwrap();
        (db, Arc::new(engine))
    }

    #[test]
    fn bounded_queue_rejects_with_busy_and_records_backpressure_metrics() {
        let (_db, engine) = open("busy", 2);
        assert_eq!(engine.metrics().request_capacity, 2);
        let gate = gate();
        let first = spawn_block(&engine, &gate);
        wait_for(&engine, "blocking request in flight", |metrics| {
            metrics.in_flight == 1 && metrics.accepted_total == 1
        });
        first.join().unwrap().unwrap();

        let mut queued = Vec::new();
        for _ in 0..2 {
            let engine = engine.clone();
            queued.push(thread::spawn(move || {
                engine.query(Query::Sources).map(|_| ())
            }));
        }
        let full = wait_for(&engine, "queue full", |metrics| {
            metrics.queued == 2 && metrics.in_flight == 1
        });
        assert_eq!(full.peak_queued, 2);

        let started = Instant::now();
        let error = engine.query(Query::Sources).unwrap_err();
        assert_eq!(error, CoreError::Busy { capacity: 2 });
        assert_eq!(error.kind(), proxybot_core::CoreErrorKind::Unavailable);
        assert_eq!(
            error.to_string(),
            "engine busy: request queue full (capacity 2)"
        );
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "queue-full rejection must not block"
        );

        let rejected = engine.metrics();
        assert_eq!(rejected.rejected_busy_total, 1);
        assert_eq!(rejected.rejected_unavailable_total, 0);
        assert_eq!(rejected.accepted_total, 3);
        assert_eq!(rejected.queued, 2);
        assert_eq!(rejected.in_flight, 1);

        release(&gate);
        for handle in queued {
            handle.join().unwrap().unwrap();
        }
        let drained = wait_for(&engine, "drain after release", |metrics| {
            metrics.queued == 0 && metrics.in_flight == 0 && metrics.completed_total == 3
        });
        assert_eq!(drained.accepted_total, 3);
        assert_eq!(drained.aborted_total, 0);
        assert_eq!(drained.rejected_busy_total, 1);
        assert_eq!(drained.peak_queued, 2);

        engine.shutdown().unwrap();
        engine.join().unwrap();
    }

    #[test]
    fn cancel_rejects_queued_work_without_waiting_for_a_full_queue() {
        let (_db, engine) = open("cancel", 1);
        let gate = gate();
        let first = spawn_block(&engine, &gate);
        wait_for(&engine, "blocking request in flight", |metrics| {
            metrics.in_flight == 1
        });
        first.join().unwrap().unwrap();

        let queued_engine = engine.clone();
        let queued = thread::spawn(move || queued_engine.query(Query::Sources).map(|_| ()));
        wait_for(&engine, "queue full", |metrics| {
            metrics.queued == 1 && metrics.in_flight == 1
        });

        let started = Instant::now();
        engine.cancel().unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "cancel must not block behind a full request queue"
        );
        release(&gate);

        let error = queued.join().unwrap().unwrap_err();
        assert_eq!(error, CoreError::Cancelled);
        engine.join().unwrap();
        let metrics = engine.metrics();
        assert_eq!(metrics.accepted_total, 2);
        assert_eq!(metrics.completed_total, 1);
        assert_eq!(metrics.aborted_total, 1);
        assert_eq!(metrics.queued, 0);
        assert_eq!(metrics.in_flight, 0);

        let after_cancel = engine.query(Query::Sources).unwrap_err();
        assert_eq!(after_cancel, CoreError::Cancelled);
        assert_eq!(engine.metrics().rejected_unavailable_total, 1);
    }

    #[test]
    fn shutdown_and_join_reject_queued_work_with_closed_and_restart_cleanly() {
        let (db, engine) = open("shutdown", 1);
        let gate = gate();
        let first = spawn_block(&engine, &gate);
        wait_for(&engine, "blocking request in flight", |metrics| {
            metrics.in_flight == 1
        });
        first.join().unwrap().unwrap();

        let queued_engine = engine.clone();
        let queued = thread::spawn(move || queued_engine.query(Query::Sources).map(|_| ()));
        wait_for(&engine, "queue full", |metrics| {
            metrics.queued == 1 && metrics.in_flight == 1
        });

        let join_engine = engine.clone();
        let joiner = thread::spawn(move || join_engine.join());
        thread::sleep(Duration::from_millis(20));
        release(&gate);
        joiner.join().unwrap().unwrap();

        let error = queued.join().unwrap().unwrap_err();
        assert_eq!(error, CoreError::Closed);
        engine.join().unwrap();
        let metrics = engine.metrics();
        assert_eq!(metrics.accepted_total, 2);
        assert_eq!(metrics.completed_total, 1);
        assert_eq!(metrics.aborted_total, 1);
        assert_eq!(metrics.queued, 0);
        assert_eq!(metrics.in_flight, 0);
        assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
        drop(engine);

        // Restart on the same SQLite path with a fresh bounded queue.
        let restarted =
            Engine::open_with_config(&db.path, EngineConfig::new("test").with_request_capacity(1))
                .unwrap();
        assert_eq!(restarted.metrics().request_capacity, 1);
        assert!(matches!(
            restarted.query(Query::Sources).unwrap(),
            QueryResponse::Sources(_)
        ));
        restarted.shutdown().unwrap();
        restarted.join().unwrap();
    }

    #[test]
    fn request_capacity_is_always_at_least_one() {
        let (_db, engine) = open("min-capacity", 0);
        assert_eq!(engine.metrics().request_capacity, 1);
        engine.shutdown().unwrap();
        engine.join().unwrap();
    }
}
