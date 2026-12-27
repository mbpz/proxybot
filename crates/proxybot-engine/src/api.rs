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
//!
//! The worker is supervised: panics are caught and transition the lifecycle to
//! a terminal failed state (`CoreError::Internal`), all direct store paths
//! (HAR, lifecycle-gated registry handle) share that rejection, and concurrent
//! `join()` callers wait on one shared completion signal until the worker has
//! actually exited. The GatewayStatus provider runs on a separate off-worker
//! status boundary with single-flight/cancel wakeups, so slow platform probes
//! cannot starve capture or persistence.

use std::any::Any;
use std::fmt;
use std::io::Write;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use proxybot_core::{
    Command, CommandResult, CoreError, DeleteDeviceResponse, EventEnvelope, GatewayControlOutcome,
    GatewayControlRequest, ListFilter, PageCursor, Query, QueryResponse, RequestDetail,
    RequestPage, RequestSummary, SetupInfo, SourceGroups, DEFAULT_REQUEST_PAGE_LIMIT,
};
use tokio::sync::broadcast;

use crate::device_registry::{DeviceRegistry, PeerObservation, VerifiedPeer};
use crate::profile::{ProfileError, ProfileLease};
use crate::store::{Captured, HarMetadata, SchemaGeneration, Store, WsFrameInput};

const ACTIVE: u8 = 0;
const CANCELLED: u8 = 1;
const CLOSED: u8 = 2;
const FAILED: u8 = 3;

const DEFAULT_EVENT_CAPACITY: usize = 512;
/// Default bounded worker-request queue capacity. Configurable through
/// [`EngineConfig::with_request_capacity`].
pub const DEFAULT_REQUEST_CAPACITY: usize = 1024;
/// Default bound on concurrent waiters for an in-flight GatewayStatus probe.
/// Configurable through [`EngineConfig::with_gateway_status_waiters`].
pub const DEFAULT_GATEWAY_STATUS_WAITERS: usize = 16;

type ReplySender<T> = mpsc::SyncSender<Result<T, CoreError>>;

/// Runtime configuration supplied by the Lite adapter (or future frontend).
#[derive(Clone)]
pub struct EngineConfig {
    /// Lite binary package version used in HAR creator metadata.
    pub app_version: String,
    /// `GET /api/setup` response; `Query::Setup` returns `Unsupported` if unset.
    pub setup: Option<SetupInfo>,
    /// Provider for `GET /api/gateway/status`; the engine does not read
    /// platform gateway files itself. It is invoked on a dedicated off-worker
    /// status boundary (single-flight, cancel-aware), never by the SQLite worker.
    pub gateway_status: Option<Arc<dyn Fn() -> proxybot_core::GatewayUiStatus + Send + Sync>>,
    /// Host-supplied typed Gateway start/stop provider. The engine validates
    /// explicit confirmation and dispatches off the store worker; the provider
    /// must call only the existing lease-/privilege-enforcing platform control
    /// paths, never an arbitrary process restart.
    pub gateway_control: Option<GatewayControlProvider>,
    /// Broadcast event ring capacity (Lite default 512).
    pub event_capacity: usize,
    /// Bounded worker request queue capacity (minimum 1). When full, callers
    /// receive `CoreError::Busy { capacity }` without blocking.
    pub request_capacity: usize,
    /// Maximum concurrent callers waiting for the off-worker GatewayStatus
    /// provider (minimum 1). Excess callers receive `CoreError::Busy` rather
    /// than piling up waiters.
    pub gateway_status_waiters: usize,
    /// Optional OS-backed single-writer profile lease. Production Lite opens
    /// acquire this before any SQLite/CA/listener work and pass it here; the
    /// engine and worker retain it until shutdown/join, so the lock is released
    /// only after runtime and SQLite writes stop.
    pub profile_lease: Option<Arc<ProfileLease>>,
}

impl EngineConfig {
    pub fn new(app_version: impl Into<String>) -> Self {
        Self {
            app_version: app_version.into(),
            setup: None,
            gateway_status: None,
            gateway_control: None,
            event_capacity: DEFAULT_EVENT_CAPACITY,
            request_capacity: DEFAULT_REQUEST_CAPACITY,
            gateway_status_waiters: DEFAULT_GATEWAY_STATUS_WAITERS,
            profile_lease: None,
        }
    }

    pub fn with_profile_lease(mut self, profile_lease: Arc<ProfileLease>) -> Self {
        self.profile_lease = Some(profile_lease);
        self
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

    pub fn with_gateway_control(mut self, provider: GatewayControlProvider) -> Self {
        self.gateway_control = Some(provider);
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

    pub fn with_gateway_status_waiters(mut self, waiters: usize) -> Self {
        self.gateway_status_waiters = waiters.max(1);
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
            .field("has_gateway_control", &self.gateway_control.is_some())
            .field("event_capacity", &self.event_capacity)
            .field("request_capacity", &self.request_capacity)
            .field("gateway_status_waiters", &self.gateway_status_waiters)
            .field("has_profile_lease", &self.profile_lease.is_some())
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
    /// Current callers waiting for an in-flight GatewayStatus probe.
    pub gateway_status_waiters: usize,
    /// GatewayStatus callers rejected immediately by the waiter bound.
    pub gateway_status_rejected_busy_total: u64,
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

    fn worker_dead(&self) {
        decrement_usize(&self.in_flight);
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
            gateway_status_waiters: 0,
            gateway_status_rejected_busy_total: 0,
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
    #[cfg(test)]
    TestPanic {
        reply: ReplySender<()>,
    },
    Control,
}

impl WorkerRequest {
    fn is_control(&self) -> bool {
        matches!(self, WorkerRequest::Control)
    }
}

pub(crate) struct Lifecycle {
    state: AtomicU8,
    failure: Mutex<Option<String>>,
}

impl Lifecycle {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(ACTIVE),
            failure: Mutex::new(None),
        }
    }

    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    pub(crate) fn rejected_error(&self) -> Option<CoreError> {
        match self.state() {
            CANCELLED => Some(CoreError::Cancelled),
            CLOSED => Some(CoreError::Closed),
            FAILED => Some(self.failure_error()),
            _ => None,
        }
    }

    fn failure_error(&self) -> CoreError {
        let detail = self.failure.lock().ok().and_then(|guard| guard.clone());
        match detail {
            Some(message) => internal(format!("engine worker failed: {message}")),
            None => internal("engine worker failed"),
        }
    }

    /// Transition to the terminal failed state and return the typed error
    /// callers should observe. The first failure detail is retained.
    fn fail(&self, message: impl Into<String>) -> CoreError {
        let message = message.into();
        if let Ok(mut failure) = self.failure.lock() {
            if failure.is_none() {
                *failure = Some(message);
            }
        }
        self.state.store(FAILED, Ordering::Release);
        self.failure_error()
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

type GatewayStatusProvider = Arc<dyn Fn() -> proxybot_core::GatewayUiStatus + Send + Sync>;
/// Host-injected typed Gateway control provider (see `GatewayControlRequest`).
pub type GatewayControlProvider =
    Arc<dyn Fn(GatewayControlRequest) -> Result<GatewayControlOutcome, CoreError> + Send + Sync>;

/// Single-flight off-worker control boundary. Start/stop may perform slow
/// platform work; it must never block the SQLite/capture worker. Concurrent
/// control calls are rejected with `Busy` rather than queued without bound.
struct GatewayControlRuntime {
    provider: Option<GatewayControlProvider>,
    active: AtomicBool,
}

impl GatewayControlRuntime {
    fn new(provider: Option<GatewayControlProvider>) -> Self {
        Self {
            provider,
            active: AtomicBool::new(false),
        }
    }

    fn control(
        &self,
        lifecycle: &Lifecycle,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, CoreError> {
        if let Some(error) = lifecycle.rejected_error() {
            return Err(error);
        }
        if !request.confirmed {
            return Err(CoreError::ConfirmationRequired {
                action: format!("gateway {}", request.action.as_str()),
            });
        }
        let provider = self
            .provider
            .clone()
            .ok_or_else(|| CoreError::Unsupported {
                feature: "gateway_control".into(),
            })?;
        if self
            .active
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(CoreError::Busy { capacity: 1 });
        }
        let handle = thread::Builder::new()
            .name("proxybot-gateway-control".into())
            .spawn(move || provider(request));
        let result = match handle {
            Ok(handle) => match handle.join() {
                Ok(result) => result,
                Err(_) => Err(internal("gateway control provider panicked")),
            },
            Err(error) => Err(internal(format!("spawn gateway control provider: {error}"))),
        };
        self.active.store(false, Ordering::SeqCst);
        if let Some(error) = lifecycle.rejected_error() {
            return Err(error);
        }
        result
    }
}

/// One in-flight off-worker provider invocation. Waiters share the result and
/// can leave immediately when the engine lifecycle is cancelled/closed/failed.
struct GatewayFlight {
    state: Mutex<GatewayFlightState>,
    wake: Condvar,
}

struct GatewayFlightState {
    result: Option<Result<proxybot_core::GatewayUiStatus, String>>,
}

impl GatewayFlight {
    fn new() -> Self {
        Self {
            state: Mutex::new(GatewayFlightState { result: None }),
            wake: Condvar::new(),
        }
    }

    fn wait(
        &self,
        runtime: &GatewayStatusRuntime,
        lifecycle: &Lifecycle,
    ) -> Result<proxybot_core::GatewayUiStatus, CoreError> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| internal("gateway status flight lock poisoned"))?;
        let mut counted = false;
        let outcome = loop {
            if let Some(error) = lifecycle.rejected_error() {
                break Err(error);
            }
            if let Some(result) = state.result.as_ref() {
                break match result {
                    Ok(status) => Ok(status.clone()),
                    Err(message) => Err(internal(message.clone())),
                };
            }
            if !counted {
                if !runtime.try_reserve_waiter() {
                    runtime.rejected_busy.fetch_add(1, Ordering::Relaxed);
                    break Err(CoreError::Busy {
                        capacity: runtime.max_waiters,
                    });
                }
                counted = true;
            }
            match self.wake.wait_timeout(state, Duration::from_millis(50)) {
                Ok((next, _)) => state = next,
                Err(_) => {
                    if counted {
                        runtime.waiters.fetch_sub(1, Ordering::SeqCst);
                    }
                    return Err(internal("gateway status flight lock poisoned"));
                }
            }
        };
        if counted {
            runtime.waiters.fetch_sub(1, Ordering::SeqCst);
        }
        outcome
    }

    fn complete(&self, result: Result<proxybot_core::GatewayUiStatus, String>) {
        if let Ok(mut state) = self.state.lock() {
            state.result = Some(result);
            self.wake.notify_all();
        }
    }

    fn notify_all(&self) {
        // Locking avoids losing a wake that races the waiter's check/wait.
        let _guard = self.state.lock();
        self.wake.notify_all();
    }
}

/// Off-worker gateway status boundary. Platform probing (`ps`/`ifconfig`/
/// `route`) is a user-supplied provider that must never run on the store
/// worker: a slow/blocked/panicking provider gets its own thread, concurrent
/// callers share one in-flight invocation, the waiter count is bounded, and
/// capture/query keep flowing.
struct GatewayStatusRuntime {
    provider: Option<GatewayStatusProvider>,
    active: Mutex<Option<Arc<GatewayFlight>>>,
    max_waiters: usize,
    waiters: AtomicUsize,
    rejected_busy: AtomicU64,
}

impl GatewayStatusRuntime {
    fn new(provider: Option<GatewayStatusProvider>, max_waiters: usize) -> Self {
        Self {
            provider,
            active: Mutex::new(None),
            max_waiters: max_waiters.max(1),
            waiters: AtomicUsize::new(0),
            rejected_busy: AtomicU64::new(0),
        }
    }

    fn try_reserve_waiter(&self) -> bool {
        let mut current = self.waiters.load(Ordering::SeqCst);
        loop {
            if current >= self.max_waiters {
                return false;
            }
            match self.waiters.compare_exchange_weak(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    fn waiter_count(&self) -> usize {
        self.waiters.load(Ordering::SeqCst)
    }

    fn rejected_busy_count(&self) -> u64 {
        self.rejected_busy.load(Ordering::Relaxed)
    }

    fn query(
        self: &Arc<Self>,
        lifecycle: &Lifecycle,
    ) -> Result<proxybot_core::GatewayUiStatus, CoreError> {
        if let Some(error) = lifecycle.rejected_error() {
            return Err(error);
        }
        let Some(provider) = self.provider.clone() else {
            return Err(CoreError::Unsupported {
                feature: "gateway_status".into(),
            });
        };
        let flight = {
            let mut active = self
                .active
                .lock()
                .map_err(|_| internal("gateway status state lock poisoned"))?;
            if let Some(flight) = active.as_ref() {
                flight.clone()
            } else {
                let flight = Arc::new(GatewayFlight::new());
                *active = Some(flight.clone());
                let runtime = self.clone();
                let spawn_flight = flight.clone();
                let spawned = thread::Builder::new()
                    .name("proxybot-gateway-status".into())
                    .spawn(move || {
                        let result = catch_unwind(AssertUnwindSafe(|| provider()));
                        let mapped = match result {
                            Ok(status) => Ok(status),
                            Err(payload) => Err(format!(
                                "gateway status provider panicked: {}",
                                panic_message(payload)
                            )),
                        };
                        // Clear the active slot before publishing completion so
                        // a later query starts a fresh probe instead of reusing
                        // an already completed flight.
                        if let Ok(mut active) = runtime.active.lock() {
                            let clear = active
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, &spawn_flight));
                            if clear {
                                *active = None;
                            }
                        }
                        spawn_flight.complete(mapped);
                    });
                if let Err(error) = spawned {
                    *active = None;
                    return Err(internal(format!("spawn gateway status provider: {error}")));
                }
                flight
            }
        };
        flight.wait(self, lifecycle)
    }

    fn notify_waiters(&self) {
        if let Ok(active) = self.active.lock() {
            if let Some(flight) = active.as_ref() {
                flight.notify_all();
            }
        }
    }
}

struct JoinState {
    handle: Option<JoinHandle<()>>,
    completed: bool,
    panic_message: Option<String>,
}

/// Shared join completion: every concurrent joiner waits until the single
/// worker handle has actually finished, not just the first caller that took it.
struct JoinCoordinator {
    state: Mutex<JoinState>,
    done: Condvar,
}

impl JoinCoordinator {
    fn new(handle: JoinHandle<()>) -> Self {
        Self {
            state: Mutex::new(JoinState {
                handle: Some(handle),
                completed: false,
                panic_message: None,
            }),
            done: Condvar::new(),
        }
    }

    fn join(&self) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "engine join lock poisoned".to_string())?;
        if !state.completed {
            if let Some(handle) = state.handle.take() {
                drop(state);
                let outcome = handle.join();
                state = self
                    .state
                    .lock()
                    .map_err(|_| "engine join lock poisoned".to_string())?;
                state.completed = true;
                if let Err(payload) = outcome {
                    if state.panic_message.is_none() {
                        state.panic_message = Some(panic_message(payload));
                    }
                }
                self.done.notify_all();
            } else {
                while !state.completed {
                    state = self
                        .done
                        .wait(state)
                        .map_err(|_| "engine join lock poisoned".to_string())?;
                }
            }
        }
        let panic_message = state.panic_message.clone();
        drop(state);
        match panic_message {
            Some(message) => Err(message),
            None => Ok(()),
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

fn map_profile_error(error: ProfileError) -> CoreError {
    match error {
        ProfileError::Schema(schema) => CoreError::Unsupported {
            feature: format!("schema compatibility: {schema}"),
        },
        other => internal(other.to_string()),
    }
}

/// Shared runtime handle. Cheap to put in `Arc`; not `Clone` because dropping
/// the last handle stops and joins the supervised worker thread.
pub struct Engine {
    tx: Mutex<mpsc::SyncSender<WorkerRequest>>,
    events: broadcast::Sender<EventEnvelope>,
    lifecycle: Arc<Lifecycle>,
    join: JoinCoordinator,
    metrics: Arc<EngineMetrics>,
    gateway_status: Arc<GatewayStatusRuntime>,
    gateway_control: GatewayControlRuntime,
    /// Same connection as the worker; used only for streaming HAR export
    /// because the `Write` sink is borrowed and cannot cross the worker queue.
    store_handle: Store,
    /// Retain the profile lease for the engine's full lifetime. A clone also
    /// lives in the worker config until the worker exits.
    _profile_lease: Option<Arc<ProfileLease>>,
}

impl Engine {
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        Self::open_with_config(path, EngineConfig::default())
    }

    pub fn open_with_config(path: &Path, config: EngineConfig) -> Result<Self, CoreError> {
        Self::open_inner(path, config).map_err(map_profile_error)
    }

    /// Profile-aware open returning the typed profile/schema error before any
    /// migration/write occurs. The lease must already be acquired and cover
    /// the database directory.
    pub fn open_with_profile(
        path: &Path,
        config: EngineConfig,
        profile_lease: Arc<ProfileLease>,
    ) -> Result<Self, ProfileError> {
        Self::open_inner(path, config.with_profile_lease(profile_lease))
    }

    fn open_inner(path: &Path, mut config: EngineConfig) -> Result<Self, ProfileError> {
        if let Some(lease) = config.profile_lease.as_deref() {
            lease.ensure_covers_file(path)?;
        }
        let store = Store::open_with_schema_policy(
            path,
            &config.app_version,
            config.profile_lease.as_deref(),
        )?;
        let store_handle = store.clone();
        let request_capacity = config.request_capacity.max(1);
        let (tx, rx) = mpsc::sync_channel(request_capacity);
        let (events, _) = broadcast::channel(config.event_capacity.max(1));
        let lifecycle = Arc::new(Lifecycle::new());
        let metrics = Arc::new(EngineMetrics::new(request_capacity));
        // The user provider is invoked only by the dedicated status boundary,
        // never by the store worker.
        let gateway_status = Arc::new(GatewayStatusRuntime::new(
            config.gateway_status.take(),
            config.gateway_status_waiters.max(1),
        ));
        let gateway_control = GatewayControlRuntime::new(config.gateway_control.take());
        let worker_lifecycle = lifecycle.clone();
        let worker_events = events.clone();
        let worker_metrics = metrics.clone();
        let worker_gateway_status = gateway_status.clone();
        let profile_lease = config.profile_lease.clone();
        let handle = thread::Builder::new()
            .name("proxybot-engine".into())
            .spawn(move || {
                worker_thread(
                    store,
                    rx,
                    worker_events,
                    config,
                    worker_lifecycle,
                    worker_metrics,
                    worker_gateway_status,
                )
            })
            .map_err(|error| ProfileError::io(None, "spawn engine worker", error))?;
        Ok(Self {
            tx: Mutex::new(tx),
            events,
            lifecycle,
            join: JoinCoordinator::new(handle),
            metrics,
            gateway_status,
            gateway_control,
            store_handle,
            _profile_lease: profile_lease,
        })
    }

    /// Negotiated schema generation recorded in the open database.
    pub fn schema_generation(&self) -> SchemaGeneration {
        self.store_handle.schema_generation()
    }

    /// Current bounded-admission / queue metrics snapshot.
    pub fn metrics(&self) -> EngineMetricsSnapshot {
        let mut snapshot = self.metrics.snapshot();
        snapshot.gateway_status_waiters = self.gateway_status.waiter_count();
        snapshot.gateway_status_rejected_busy_total = self.gateway_status.rejected_busy_count();
        snapshot
    }

    /// Typed read query. Mirrors the core contract and returns `CoreError`.
    ///
    /// `GatewayStatus` runs on the off-worker provider boundary so a slow or
    /// blocked platform probe never starves capture/persistence queries.
    pub fn query(&self, query: Query) -> Result<QueryResponse, CoreError> {
        if matches!(query, Query::GatewayStatus) {
            return self
                .gateway_status
                .query(&self.lifecycle)
                .map(QueryResponse::GatewayStatus);
        }
        self.send_request(|reply| WorkerRequest::Query { query, reply })
    }

    /// Typed write command (clear captures, rename/revoke/delete device).
    pub fn execute(&self, command: Command) -> Result<CommandResult, CoreError> {
        match command {
            Command::GatewayControl { request } => self
                .control_gateway(request)
                .map(CommandResult::GatewayControl),
            other => self.send_request(|reply| WorkerRequest::Execute {
                command: other,
                reply,
            }),
        }
    }

    /// Typed Gateway control through the host-injected provider. Unconfirmed
    /// requests are rejected; provider errors/panics never become success.
    pub fn control_gateway(
        &self,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, CoreError> {
        self.gateway_control.control(&self.lifecycle, request)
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
    /// checks the engine lifecycle before every read/write and rejects with
    /// `Cancelled`/`Closed`/`Internal` once the engine is no longer active.
    pub fn device_registry(&self) -> DeviceRegistry {
        self.store_handle
            .device_registry()
            .with_lifecycle(self.lifecycle.clone())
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
        self.gateway_status.notify_waiters();
        self.send_control();
        Ok(())
    }

    /// Close the engine: reject queued/future work with `CoreError::Closed`
    /// and stop the worker after the current operation. A failed engine keeps
    /// its terminal `Internal` failure state instead of being relabelled.
    pub fn shutdown(&self) -> Result<(), CoreError> {
        if self.lifecycle.state() != FAILED {
            self.lifecycle.state.store(CLOSED, Ordering::Release);
        }
        self.gateway_status.notify_waiters();
        self.send_control();
        Ok(())
    }

    /// Stop (if still active) and wait for the worker thread to exit. Every
    /// concurrent caller waits on the shared completion signal; after worker
    /// failure all joiners receive the terminal `Internal` error.
    pub fn join(&self) -> Result<(), CoreError> {
        if self.lifecycle.state() == ACTIVE {
            self.shutdown()?;
        } else {
            self.gateway_status.notify_waiters();
            self.send_control();
        }
        if let Err(message) = self.join.join() {
            let error = self
                .lifecycle
                .fail(format!("worker thread panicked: {message}"));
            self.gateway_status.notify_waiters();
            return Err(error);
        }
        if self.lifecycle.state() == FAILED {
            return Err(self.lifecycle.failure_error());
        }
        Ok(())
    }

    /// Wake the worker without ever blocking on a full request queue. The
    /// lifecycle atomic is the authoritative stop signal and the worker checks
    /// it after each operation and on its 500 ms idle timeout, so a dropped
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
            Err(_) => Err(self
                .lifecycle
                .rejected_error()
                .unwrap_or_else(|| internal("engine worker stopped unexpectedly"))),
        }
    }

    #[cfg(test)]
    fn test_block(&self, release: Arc<(Mutex<bool>, std::sync::Condvar)>) -> Result<(), CoreError> {
        self.send_request(|reply| WorkerRequest::TestBlock {
            started: reply,
            release,
        })
    }

    #[cfg(test)]
    fn test_panic_worker(&self) -> Result<(), CoreError> {
        self.send_request(|reply| WorkerRequest::TestPanic { reply })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.join();
    }
}

fn worker_thread(
    store: Store,
    rx: mpsc::Receiver<WorkerRequest>,
    events: broadcast::Sender<EventEnvelope>,
    config: EngineConfig,
    lifecycle: Arc<Lifecycle>,
    metrics: Arc<EngineMetrics>,
    gateway_status: Arc<GatewayStatusRuntime>,
) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        worker_main(
            &store,
            &rx,
            &events,
            &config,
            &lifecycle,
            &metrics,
            &gateway_status,
        )
    }));
    if let Err(payload) = outcome {
        let error = lifecycle.fail(format!("worker panicked: {}", panic_message(payload)));
        gateway_status.notify_waiters();
        metrics.worker_dead();
        drain_rejected(&rx, &metrics, &error);
    }
}

fn worker_main(
    store: &Store,
    rx: &mpsc::Receiver<WorkerRequest>,
    events: &broadcast::Sender<EventEnvelope>,
    config: &EngineConfig,
    lifecycle: &Lifecycle,
    metrics: &EngineMetrics,
    gateway_status: &GatewayStatusRuntime,
) {
    loop {
        if lifecycle.state() != ACTIVE {
            break;
        }
        // 500 ms idle poll keeps the worker responsive to a dropped control
        // wake-up while avoiding 20 Hz background wakeups in long-lived UI
        // hosts (the desktop shell idle CPU gate exposed the 50 ms cost).
        let request = match rx.recv_timeout(Duration::from_millis(500)) {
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
        let handled = catch_unwind(AssertUnwindSafe(|| {
            handle_request_borrowed(store, events, config, &request)
        }));
        match handled {
            Ok(()) => metrics.worker_finished(),
            Err(payload) => {
                let error = lifecycle.fail(format!(
                    "worker panicked while handling request: {}",
                    panic_message(payload)
                ));
                gateway_status.notify_waiters();
                metrics.worker_aborted();
                reject_request(request, error);
                break;
            }
        }
    }
    let error = lifecycle
        .rejected_error()
        .unwrap_or_else(|| internal("engine worker stopped unexpectedly"));
    drain_rejected(rx, metrics, &error);
}

fn drain_rejected(rx: &mpsc::Receiver<WorkerRequest>, metrics: &EngineMetrics, error: &CoreError) {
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
        #[cfg(test)]
        WorkerRequest::TestPanic { reply } => {
            let _ = reply.try_send(Err(error));
        }
        WorkerRequest::Control => {}
    }
}

fn handle_request_borrowed(
    store: &Store,
    events: &broadcast::Sender<EventEnvelope>,
    config: &EngineConfig,
    request: &WorkerRequest,
) {
    match request {
        WorkerRequest::Query { query, reply } => {
            let _ = reply.try_send(handle_query(store, config, query.clone()));
        }
        WorkerRequest::Execute { command, reply } => {
            let _ = reply.try_send(handle_command(store, command.clone()));
        }
        WorkerRequest::RecordCaptured { captured, reply } => {
            let result = store.insert(captured.as_ref()).map_err(map_anyhow);
            if let Ok(summary) = &result {
                let _ = events.send(EventEnvelope::Request {
                    request: Box::new(summary.clone()),
                });
            }
            let _ = reply.try_send(result);
        }
        WorkerRequest::RecordWsFrame { frame, reply } => {
            let result = store.insert_ws_frame(frame).map_err(map_anyhow);
            if result.is_ok() {
                let _ = events.send(EventEnvelope::Ws {
                    host: frame.host.clone(),
                });
            }
            let _ = reply.try_send(result);
        }
        WorkerRequest::RecordTlsAttempt {
            ts_ms,
            host,
            client_ip,
            passthrough,
            reply,
        } => {
            let result = store
                .insert_tls_attempt(*ts_ms, host, client_ip.as_deref(), *passthrough)
                .map_err(map_anyhow);
            let _ = reply.try_send(result);
        }
        WorkerRequest::UpdateResponseBody {
            id,
            bytes,
            truncated,
            headers,
            reply,
        } => {
            let result = store
                .update_response_body(*id, bytes, *truncated, headers)
                .map_err(map_anyhow);
            let _ = reply.try_send(result);
        }
        WorkerRequest::ObserveVerified {
            observation,
            now_ms,
            reply,
        } => {
            let registry = store.device_registry();
            let _ = reply.try_send(registry.observe_observation(observation, *now_ms));
        }
        #[cfg(test)]
        WorkerRequest::TestBlock { started, release } => {
            let _ = started.try_send(Ok(()));
            let (lock, condvar) = &**release;
            let mut released = lock.lock().expect("test block mutex poisoned");
            while !*released {
                released = condvar.wait(released).expect("test block condvar poisoned");
            }
        }
        #[cfg(test)]
        WorkerRequest::TestPanic { .. } => {
            panic!("simulated worker panic");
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
        Query::GatewayStatus => Err(internal(
            "gateway status is served by the off-worker status boundary",
        )),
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
        Command::GatewayControl { .. } => Err(internal(
            "gateway control must be dispatched by the Engine typed boundary",
        )),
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

    #[test]
    fn worker_panic_marks_failed_and_rejects_all_store_paths_internal() {
        let (_db, engine) = open("worker-panic", 4);
        let panic_error = engine.test_panic_worker().unwrap_err();
        assert_eq!(panic_error.kind(), proxybot_core::CoreErrorKind::Internal);
        assert!(
            panic_error.to_string().contains("simulated worker panic"),
            "unexpected panic error: {panic_error}"
        );

        let query_error = engine.query(Query::Sources).unwrap_err();
        assert_eq!(query_error.kind(), proxybot_core::CoreErrorKind::Internal);
        assert!(
            query_error.to_string().contains("engine worker failed"),
            "failed worker must not be reported as Closed: {query_error}"
        );

        let har_error = engine
            .har_summary(&ListFilter::default(), None)
            .unwrap_err();
        assert_eq!(har_error.kind(), proxybot_core::CoreErrorKind::Internal);
        let mut sink = Vec::new();
        let write_error = engine
            .write_har(&ListFilter::default(), None, &mut sink)
            .unwrap_err();
        assert_eq!(write_error.kind(), proxybot_core::CoreErrorKind::Internal);

        let observation = crate::device_registry::PeerObservation {
            transport: proxybot_core::DeviceTransport::WireGuard,
            identity_source: proxybot_core::IdentitySource::WireGuardPeer,
            confidence: proxybot_core::Confidence::Confirmed,
            peer: crate::device_registry::ObservedPeer::WireGuardPeer {
                transport_peer_id: "failed-worker-key".into(),
                tunnel_addr: "10.7.0.45".parse().unwrap(),
                display_name: Some("failed-worker".into()),
            },
            network: "net-a".into(),
            generation: 1,
            instance_id: "gw-1".into(),
        };
        let registry_error = engine
            .device_registry()
            .observe_observation(&observation, 100)
            .unwrap_err();
        assert_eq!(
            registry_error.kind(),
            proxybot_core::CoreErrorKind::Internal
        );
        let list_error = engine.device_registry().list_devices().unwrap_err();
        assert_eq!(list_error.kind(), proxybot_core::CoreErrorKind::Internal);

        let join_error = engine.join().unwrap_err();
        assert_eq!(join_error.kind(), proxybot_core::CoreErrorKind::Internal);
        assert!(
            join_error.to_string().contains("engine worker failed"),
            "join must surface failed worker state: {join_error}"
        );
        let after_join = engine.query(Query::Sources).unwrap_err();
        assert_eq!(after_join.kind(), proxybot_core::CoreErrorKind::Internal);
    }

    #[test]
    fn concurrent_join_all_wait_until_worker_exits() {
        let (_db, engine) = open("concurrent-join", 4);
        let gate = gate();
        let blocked = spawn_block(&engine, &gate);
        wait_for(&engine, "blocking request in flight", |metrics| {
            metrics.in_flight == 1
        });
        blocked.join().unwrap().unwrap();

        let (tx, rx) = mpsc::channel();
        let mut joiners = Vec::new();
        for id in 0..2 {
            let engine = engine.clone();
            let tx = tx.clone();
            joiners.push(thread::spawn(move || {
                let started = Instant::now();
                let result = engine.join();
                let _ = tx.send((id, started.elapsed(), result));
            }));
        }
        drop(tx);
        thread::sleep(Duration::from_millis(200));
        assert!(
            rx.try_recv().is_err(),
            "no concurrent join may return before the worker exits"
        );

        release(&gate);
        let mut completed = Vec::new();
        for _ in 0..2 {
            let (id, elapsed, result) = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("both join callers must return after worker exit");
            result.unwrap_or_else(|error| panic!("join caller {id} failed: {error}"));
            assert!(
                elapsed >= Duration::from_millis(150),
                "join caller {id} returned before the blocked worker exited: {elapsed:?}"
            );
            completed.push(id);
        }
        completed.sort_unstable();
        assert_eq!(completed, vec![0, 1]);
        for joiner in joiners {
            joiner.join().unwrap();
        }
    }
}
