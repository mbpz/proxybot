//! Typed engine API: commands/queries/events, synchronous adapter calls and a
//! supervised worker thread with cancel / shutdown / join.
//!
//! The worker owns the SQLite connection and serializes mutations/queries.
//! `Engine` handles may be shared behind an `Arc` (see the Lite adapter) and
//! every call crosses the typed boundary below; domain failures are mapped to
//! `proxybot_core::CoreError` so adapters can branch on `CoreErrorKind`.

use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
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

type ReplySender<T> = mpsc::Sender<Result<T, CoreError>>;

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
}

impl EngineConfig {
    pub fn new(app_version: impl Into<String>) -> Self {
        Self {
            app_version: app_version.into(),
            setup: None,
            gateway_status: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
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
            .finish()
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
    Control,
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
    tx: Mutex<mpsc::Sender<WorkerRequest>>,
    events: broadcast::Sender<EventEnvelope>,
    lifecycle: Arc<Lifecycle>,
    join: Mutex<Option<JoinHandle<()>>>,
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
        let (tx, rx) = mpsc::channel();
        let (events, _) = broadcast::channel(config.event_capacity.max(1));
        let lifecycle = Arc::new(Lifecycle::new());
        let worker_lifecycle = lifecycle.clone();
        let worker_events = events.clone();
        let handle = thread::Builder::new()
            .name("proxybot-engine".into())
            .spawn(move || worker_main(store, rx, worker_events, config, worker_lifecycle))
            .map_err(|error| internal(format!("spawn engine worker: {error}")))?;
        Ok(Self {
            tx: Mutex::new(tx),
            events,
            lifecycle,
            join: Mutex::new(Some(handle)),
            store_handle,
        })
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

    fn send_control(&self) {
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.send(WorkerRequest::Control);
        }
    }

    fn send_request<T>(
        &self,
        build: impl FnOnce(ReplySender<T>) -> WorkerRequest,
    ) -> Result<T, CoreError> {
        if let Some(error) = self.lifecycle.rejected_error() {
            return Err(error);
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        let request = build(reply_tx);
        let sent = self
            .tx
            .lock()
            .map_err(|_| internal("engine request lock poisoned"))?
            .send(request);
        if sent.is_err() {
            return Err(self.lifecycle.rejected_error().unwrap_or(CoreError::Closed));
        }
        match reply_rx.recv() {
            Ok(result) => result,
            Err(_) => Err(self.lifecycle.rejected_error().unwrap_or(CoreError::Closed)),
        }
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
        if matches!(request, WorkerRequest::Control) {
            if lifecycle.state() != ACTIVE {
                break;
            }
            continue;
        }
        if let Some(error) = lifecycle.rejected_error() {
            reject_request(request, error);
            break;
        }
        handle_request(&store, &events, &config, request);
    }
}

fn reject_request(request: WorkerRequest, error: CoreError) {
    match request {
        WorkerRequest::Query { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::Execute { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::RecordCaptured { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::RecordWsFrame { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::RecordTlsAttempt { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::UpdateResponseBody { reply, .. } => {
            let _ = reply.send(Err(error));
        }
        WorkerRequest::ObserveVerified { reply, .. } => {
            let _ = reply.send(Err(error));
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
