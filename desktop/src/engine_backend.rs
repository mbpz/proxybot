//! Real `proxybot-engine` backend for the Rune desktop shell (PB2-D3 / MIN-34).
//!
//! This module is the only production `BridgeBackend`. It acquires the D2
//! `ProfileLease` before opening the real `Engine`/SQLite store and before
//! starting the `CaptureRuntime` listeners/CA; the lease, engine and runtime
//! are held by a bridge-owned `EngineResources` guard that is released only
//! after capture runtime shutdown/join, engine shutdown/join and the event
//! forwarder thread have completed. All calls run on the dedicated
//! `pb2-engine-backend` worker thread (never on the Rune UI thread).
//!
//! The backend never falls back to a mock or a different profile. Busy
//! profiles and incompatible schemas surface as typed `BridgeBackendError`
//! kinds (`ProfileBusy`, `ProfileSchema`) without opening the store or binding
//! listeners.

use crate::bridge::{
    AppSnapshot, BackendErrorKind, BridgeBackend, BridgeBackendError, BridgeBackendEvent,
    DeviceSummary, GatewaySummary, ProfileSummary, SetupSummary, SourceRow, TrafficRow,
};
use crate::redaction::{RedactedText, redact_text};
use proxybot_core::{
    Command, CommandResult, ListFilter, PageCursor, Query, QueryResponse, SetupInfo,
};
use proxybot_engine::profile::ProfileError;
use proxybot_engine::rules::Rules;
use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, ProfileLease,
    RuntimeConfig,
};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{RwLock, mpsc};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_JOIN_TIMEOUT_MS: u64 = 500;
const EVENT_CHANNEL_CAPACITY: usize = 64;
const REQUEST_PAGE_LIMIT: usize = 1_000;

/// Explicit desktop engine/profile configuration injected by `AppConfig`.
/// Tests and headless/release gates always pass a temporary profile directory
/// and reserved ports; production defaults to the platform data directory.
#[derive(Debug, Clone)]
pub struct EngineBackendOptions {
    pub data_dir: PathBuf,
    pub proxy_listen: SocketAddr,
    pub transparent_listen: SocketAddr,
    pub explicit_proxy: SocketAddr,
    pub web_port: u16,
    pub ca_port: u16,
    pub traffic_rows: usize,
    pub runtime_join_timeout_ms: u64,
}

impl EngineBackendOptions {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        data_dir: PathBuf,
        proxy_port: u16,
        transparent_port: u16,
        web_port: u16,
        ca_port: u16,
        bind_lan: bool,
        traffic_rows: usize,
    ) -> Self {
        let proxy_ip = if bind_lan {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            IpAddr::V4(Ipv4Addr::LOCALHOST)
        };
        Self {
            data_dir,
            proxy_listen: SocketAddr::new(proxy_ip, proxy_port),
            transparent_listen: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), transparent_port),
            explicit_proxy: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), proxy_port),
            web_port,
            ca_port,
            traffic_rows: traffic_rows.max(1),
            runtime_join_timeout_ms: DEFAULT_JOIN_TIMEOUT_MS,
        }
    }
}

struct EngineResources {
    lease: Option<Arc<ProfileLease>>,
    engine: Option<Arc<Engine>>,
    runtime: Option<CaptureRuntime<NoHandoff>>,
    event_thread: Option<std::thread::JoinHandle<()>>,
    event_rx: Option<mpsc::Receiver<BridgeBackendEvent>>,
    setup: SetupInfo,
    profile_label: String,
    traffic_rows: usize,
}

impl EngineResources {
    fn shutdown(&mut self) {
        // CaptureRuntime shutdown joins proxy/transparent listeners and the
        // engine worker; drop it before explicitly joining engine/worker.
        if let Some(mut runtime) = self.runtime.take() {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                let _ = rt.block_on(runtime.shutdown());
                drop(rt);
            }
            drop(runtime);
        }
        if let Some(engine) = self.engine.take() {
            let _ = engine.shutdown();
            let _ = engine.join();
            drop(engine);
        }
        // Drop any unconsumed event receiver so a forwarder blocked on send
        // can exit, then join it before the profile lease is released.
        drop(self.event_rx.take());
        if let Some(thread) = self.event_thread.take() {
            let _ = thread.join();
        }
        // Lease is deliberately released last: after listeners, engine
        // worker/SQLite writers and the event thread are all stopped.
        drop(self.lease.take());
    }

    fn build_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        let engine = self.engine.as_ref().ok_or_else(|| {
            BridgeBackendError::new(BackendErrorKind::Backend, "engine is not open")
        })?;
        let setup = match engine.query(Query::Setup).map_err(map_core_error)? {
            QueryResponse::Setup(setup) => setup,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected Setup response",
                ));
            }
        };
        let sources_groups = match engine.query(Query::Sources).map_err(map_core_error)? {
            QueryResponse::Sources(groups) => groups,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected Sources response",
                ));
            }
        };
        let devices_raw = match engine.query(Query::ListDevices).map_err(map_core_error)? {
            QueryResponse::Devices(devices) => devices,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected ListDevices response",
                ));
            }
        };
        let gateway_raw = match engine.query(Query::GatewayStatus).map_err(map_core_error)? {
            QueryResponse::GatewayStatus(status) => status,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected GatewayStatus response",
                ));
            }
        };

        let mut traffic = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        while traffic.len() < self.traffic_rows {
            let want = (self.traffic_rows - traffic.len()).min(REQUEST_PAGE_LIMIT);
            let page = match engine
                .query(Query::ListRequests {
                    filter: ListFilter::default(),
                    limit: want,
                    cursor,
                })
                .map_err(map_core_error)?
            {
                QueryResponse::Requests(page) => page,
                _ => {
                    return Err(BridgeBackendError::new(
                        BackendErrorKind::Backend,
                        "engine returned unexpected ListRequests response",
                    ));
                }
            };
            let mut added = 0usize;
            for summary in page.items {
                if traffic.len() >= self.traffic_rows {
                    break;
                }
                traffic.push(TrafficRow {
                    id: summary.id.max(0) as u64,
                    method: clean(&summary.method),
                    host: clean(&summary.host),
                    path: clean(&summary.path),
                    status: summary.status.unwrap_or(0),
                    duration_ms: summary.duration_ms.unwrap_or(0).min(u64::from(u32::MAX)) as u32,
                    source: clean(&summary.source_type),
                });
                added += 1;
            }
            if added == 0 || page.next_cursor.is_none() {
                break;
            }
            cursor = match page.next_cursor.as_deref().and_then(PageCursor::parse) {
                Some(cursor) => Some(cursor),
                None => break,
            };
        }

        let mut devices: Vec<DeviceSummary> = devices_raw
            .into_iter()
            .map(|device| DeviceSummary {
                id: clean(&device.device_id),
                display_name: clean(&device.display_name),
                transport: clean(device.transport.as_str()),
                status: clean(device.status.as_str()),
                confidence: clean(&device.confidence),
            })
            .collect();
        // Preserve devices' stable input order but redact all arbitrary strings.
        devices.truncate(2_000);

        let mut sources: Vec<SourceRow> = sources_groups
            .sources
            .into_iter()
            .map(|source| SourceRow {
                client_ip: clean(source.client_ip.as_deref().unwrap_or("-")),
                source_type: clean(&source.source_type),
                identity_source: clean(&source.identity_source),
                confidence: clean(&source.confidence),
                device_id: clean(source.device_id.as_deref().unwrap_or("-")),
                count: source.count.max(0) as u64,
                last_ts_ms: source.last_ts.max(0) as u64,
            })
            .collect();
        sources.truncate(2_000);

        let schema = engine.schema_generation();
        let gateway = map_gateway(&gateway_raw);
        Ok(AppSnapshot {
            revision: next_revision(),
            captured_at_ms: now_ms(),
            profile: ProfileSummary {
                label: clean(&self.profile_label),
                ownership: "D2 ProfileLease held by bridge backend; UI thread never opens SQLite/CA/listeners; released after task/runtime/engine join".into(),
                schema_generation: schema.generation,
                schema_min_reader: schema.min_reader,
                schema_max_writer: schema.max_writer,
            },
            traffic,
            sources,
            devices,
            gateway,
            setup: SetupSummary {
                platform: clean(&setup.platform),
                proxy_port: setup.proxy_port,
                transparent_port: setup.transparent_port,
                web_port: setup.web_port,
                ca_port: setup.ca_port,
                lan_hint: clean(&setup.lan_ip),
            },
            capabilities: vec!["proxy".into(), "transparent".into(), "tls_mitm".into()],
        })
    }
}

impl Drop for EngineResources {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Production `BridgeBackend` implementation backed by the real engine/store/
/// profile lease/capture runtime. The backend is lazy: the bridge worker thread
/// calls `ensure_open` on `initial_snapshot`, so profile acquisition and engine
/// opening never run on the UI thread.
pub struct EngineBackend {
    options: EngineBackendOptions,
    inner: Option<EngineResources>,
}

impl EngineBackend {
    pub fn new(options: EngineBackendOptions) -> Self {
        Self {
            options,
            inner: None,
        }
    }

    /// Open the real profile lease -> Engine/Store -> CA/listeners/runtime.
    /// Exposed for integration tests and diagnostics; production calls it
    /// through `BridgeBackend` on the dedicated backend worker thread.
    pub fn open_now(&mut self) -> Result<(), BridgeBackendError> {
        if self.inner.is_some() {
            return Ok(());
        }
        self.inner = Some(self.open_resources()?);
        Ok(())
    }

    fn open_resources(&self) -> Result<EngineResources, BridgeBackendError> {
        let options = &self.options;
        let data_dir = &options.data_dir;
        // 1. D2 ProfileLease must be acquired before any DB/CA/listener work.
        let lease =
            Arc::new(ProfileLease::acquire(data_dir).map_err(|error| map_profile_error(&error))?);
        let engine_resources = EngineResources {
            lease: Some(lease),
            engine: None,
            runtime: None,
            event_thread: None,
            event_rx: None,
            setup: build_setup(options),
            profile_label: profile_label(data_dir),
            traffic_rows: options.traffic_rows,
        };
        // If any subsequent step fails, Drop of the partially-filled guard
        // releases the lease after shutting down anything already started.
        let mut resources = engine_resources;
        let lease = resources
            .lease
            .clone()
            .expect("lease inserted immediately above");
        let setup = resources.setup.clone();
        let gateway_dir = data_dir.clone();
        let engine_config = EngineConfig::new(APP_VERSION)
            .with_setup(setup)
            .with_gateway_status(Arc::new(move || {
                proxybot_engine::gateway::ui::current_status(&gateway_dir)
            }))
            .with_event_capacity(512)
            .with_profile_lease(lease.clone());
        let database_path = data_dir.join("history.sqlite");
        // 2. Engine/Store schema negotiation/migration happens before rules,
        // CA files, listeners or discovery metadata are touched.
        let engine = match Engine::open_with_profile(&database_path, engine_config, lease.clone()) {
            Ok(engine) => Arc::new(engine),
            Err(error) => {
                resources.shutdown();
                return Err(map_profile_error(&error));
            }
        };
        resources.engine = Some(engine.clone());

        // 3. Rules/passthrough files are inside the leased profile directory.
        let rules_path = data_dir.join("rules").join("rules.yaml");
        if let Err(error) = std::fs::create_dir_all(data_dir.join("rules")) {
            resources.shutdown();
            return Err(BridgeBackendError::new(
                BackendErrorKind::Runtime,
                format!("create rules directory: {error}"),
            ));
        }
        if let Err(error) = Rules::ensure_file(&rules_path) {
            resources.shutdown();
            return Err(BridgeBackendError::new(
                BackendErrorKind::Runtime,
                format!("prepare rules file: {error}"),
            ));
        }
        let rules = Arc::new(RwLock::new(Rules::load_or_default(&rules_path)));
        let passthrough_path = data_dir.join("rules").join("passthrough.txt");
        let passthrough = Arc::new(RwLock::new(load_passthrough(&passthrough_path)));

        // 4. Subscribe before starting capture listeners so worker events are
        // captured from the first request.
        let mut events_rx = engine.subscribe();
        let (event_tx, event_rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let event_thread = match std::thread::Builder::new()
            .name("pb2-engine-events".into())
            .spawn(move || {
                loop {
                    match events_rx.blocking_recv() {
                        Ok(proxybot_core::EventEnvelope::Request { request }) => {
                            let event = BridgeBackendEvent::Traffic {
                                id: request.id,
                                ts_ms: request.ts,
                            };
                            if event_tx.blocking_send(event).is_err() {
                                break;
                            }
                        }
                        Ok(proxybot_core::EventEnvelope::Ws { .. }) => {
                            if event_tx.blocking_send(BridgeBackendEvent::Ws).is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            if event_tx
                                .blocking_send(BridgeBackendEvent::Lagged { skipped })
                                .is_err()
                            {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }) {
            Ok(thread) => thread,
            Err(error) => {
                resources.shutdown();
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Runtime,
                    format!("spawn engine event forwarder: {error}"),
                ));
            }
        };
        resources.event_thread = Some(event_thread);
        resources.event_rx = Some(event_rx);

        // 5. CaptureRuntime holds the same profile lease and owns CA/derived
        // certs + explicit proxy/transparent listeners. It is created on the
        // backend worker thread, never the Rune UI thread.
        let sink: Arc<dyn CaptureSink> = engine.clone();
        let control: Arc<dyn EngineControl> = engine.clone();
        let runtime_config = RuntimeConfig::new(
            options.proxy_listen,
            options.transparent_listen,
            options.explicit_proxy,
            data_dir,
            sink,
            control,
            rules,
            passthrough,
            NoHandoff,
        )
        .with_join_timeout(Duration::from_millis(
            options.runtime_join_timeout_ms.max(50),
        ))
        .with_profile_lease(lease);
        let runtime_result: Result<CaptureRuntime<NoHandoff>, String> =
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt
                    .block_on(CaptureRuntime::start(runtime_config))
                    .map_err(|error| format!("{error:#}")),
                Err(error) => Err(format!("build capture runtime starter: {error}")),
            };
        match runtime_result {
            Ok(runtime) => resources.runtime = Some(runtime),
            Err(message) => {
                resources.shutdown();
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Runtime,
                    format!("capture runtime start failed: {message}"),
                ));
            }
        }
        Ok(resources)
    }

    fn ensure_open(&mut self) -> Result<(), BridgeBackendError> {
        self.open_now()
    }

    fn snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        self.ensure_open()?;
        self.inner
            .as_mut()
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?
            .build_snapshot()
    }
}

impl BridgeBackend for EngineBackend {
    fn initial_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        self.snapshot()
    }

    fn refresh_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        self.snapshot()
    }

    fn clear_traffic(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.as_ref())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        match engine
            .execute(Command::ClearCaptures)
            .map_err(map_core_error)?
        {
            CommandResult::CapturesCleared => {}
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected ClearCaptures result",
                ));
            }
        }
        self.snapshot()
    }

    fn reconnect_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        if self.inner.is_none() {
            // Reconnect after Busy/schema/startup failure retries the same
            // explicitly injected profile; it never switches profiles.
            self.ensure_open()?;
        }
        self.snapshot()
    }

    fn take_event_stream(&mut self) -> Option<mpsc::Receiver<BridgeBackendEvent>> {
        self.inner
            .as_mut()
            .and_then(|resources| resources.event_rx.take())
    }

    fn shutdown(&mut self) {
        if let Some(mut resources) = self.inner.take() {
            resources.shutdown();
        }
    }
}

impl Drop for EngineBackend {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn build_setup(options: &EngineBackendOptions) -> SetupInfo {
    let lan_ip = proxybot_engine::platform::lan_ip();
    let data_dir = options.data_dir.display().to_string();
    SetupInfo {
        platform: std::env::consts::OS.into(),
        data_dir,
        passthrough_path: proxybot_engine::platform::passthrough_path(&options.data_dir)
            .display()
            .to_string(),
        gateway_supported: cfg!(target_os = "macos"),
        lan_ip: lan_ip.clone(),
        quic_policy: "allow".into(),
        proxy_port: options.proxy_listen.port(),
        transparent_port: options.transparent_listen.port(),
        web_port: options.web_port,
        ca_port: options.ca_port,
        ca_url: if options.ca_port == 0 {
            String::new()
        } else {
            format!("http://{lan_ip}:{}/ca.crt", options.ca_port)
        },
        ca_page_url: if options.ca_port == 0 {
            String::new()
        } else {
            format!("http://{lan_ip}:{}/", options.ca_port)
        },
        gateway_active: false,
    }
}

fn load_passthrough(path: &Path) -> Vec<String> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            path,
            "# Host suffixes to pass through WITHOUT TLS interception.\n# One suffix per line; subdomains match automatically.\n",
        );
    }
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn profile_label(data_dir: &Path) -> String {
    data_dir
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("default")
        .to_string()
}

fn clean(raw: &str) -> String {
    redact_text(raw)
}

fn map_profile_error(error: &ProfileError) -> BridgeBackendError {
    let kind = match error {
        ProfileError::Busy { .. } => BackendErrorKind::ProfileBusy,
        ProfileError::Schema(_) => BackendErrorKind::ProfileSchema,
        _ => BackendErrorKind::Profile,
    };
    BridgeBackendError::new(kind, error.to_string())
}

fn map_core_error(error: proxybot_core::CoreError) -> BridgeBackendError {
    BridgeBackendError::new(BackendErrorKind::Storage, error.to_string())
}

fn map_gateway(status: &proxybot_core::GatewayUiStatus) -> GatewaySummary {
    let state = if !status.supported {
        "unsupported".to_string()
    } else if status.available {
        "available".to_string()
    } else {
        status.health.clone()
    };
    let transport = status
        .transport
        .clone()
        .unwrap_or_else(|| status.source.clone());
    let active_peers = status
        .peers
        .iter()
        .filter(|peer| peer.online)
        .count()
        .min(u32::MAX as usize) as u32;
    let mut detail = format!(
        "source={} health={} available={} peers={} errors={}",
        status.source,
        status.health,
        status.available,
        status.peers.len(),
        status.recovery.errors.len()
    );
    if let Some(endpoint) = &status.listen_endpoint {
        detail.push_str(&format!(" listen={endpoint}"));
    }
    if let Some(error) = &status.error {
        detail.push_str(&format!(" error={error}"));
    }
    if !status.recovery.errors.is_empty() {
        detail.push_str(&format!(" recovery={}", status.recovery.errors.join(" | ")));
    }
    GatewaySummary {
        state: clean(&state),
        transport: clean(&transport),
        active_peers,
        detail: RedactedText::new(detail),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn next_revision() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::SeqCst)
}
