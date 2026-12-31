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
    DeviceSummary, GatewaySummary, ProfileSummary, SetupSummary, SourceRow, TrafficDetailRequest,
    TrafficDetailView, TrafficExportRequest, TrafficExportResult, TrafficQueryData,
    TrafficQueryRequest, TrafficRow,
};
use crate::d5_bridge::{D5DeviceCommandOutcome, D5DeviceData, D5DeviceRequest, D5SetupData};
use crate::d5_models::D5DeviceCommand;
use crate::doctor::{GatewayDoctorCheck, GatewayDoctorReport, GatewayDoctorStatus};
use crate::lan::usable_lan_ip;
use crate::redaction::{RedactedText, redact_text};
use crate::traffic::{
    BoundedVecWriter, DETAIL_WS_FRAME_LIMIT, HAR_EXPORT_MAX_BYTES, MAX_TRAFFIC_ENGINE_PAGE,
    MAX_TRAFFIC_SCAN_ROWS, cursor_from_row, export_summary_from_metadata,
};
use proxybot_core::{
    CaCertificate, Command, CommandResult, CoreError, DeviceRecord, GatewayControlAction,
    GatewayControlOutcome, GatewayControlRequest, GatewayUiStatus, PageCursor, Query,
    QueryResponse, SetupInfo, SourceGroups, TrafficPolicy, TransportId,
};
use proxybot_engine::gateway::peer_admin::{GatewayPeerAdmin, PeerAdminError};
use proxybot_engine::gateway::wireguard_peer::{PeerSummary, WireGuardServerConfig};
use proxybot_engine::profile::ProfileError;
use proxybot_engine::rules::Rules;
use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, ProfileCapability,
    ProfileClient, ProfileLease, ProfileMetadata, ProfilePorts, RuntimeConfig,
};
use proxybot_engine::{PeerAdminCommand, PeerAdminResponse};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{RwLock, mpsc};

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const DEFAULT_JOIN_TIMEOUT_MS: u64 = 500;
const EVENT_CHANNEL_CAPACITY: usize = 64;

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
        _traffic_rows: usize,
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
    profile_path: String,
    ca_fingerprint_sha256: Option<String>,
    profile_notices: Vec<String>,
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
        // Drop any unconsumed event receiver first so a forwarder blocked on
        // sending an event can observe the closed channel and exit.
        drop(self.event_rx.take());
        if let Some(engine) = self.engine.take() {
            let _ = engine.shutdown();
            let _ = engine.join();
            // Dropping the last Arc<Engine> closes its broadcast event sender,
            // which wakes the event forwarder blocked in events_rx.recv().
            drop(engine);
        }
        if let Some(thread) = self.event_thread.take() {
            let _ = thread.join();
        }
        // Remove this owner's discovery document after runtime/engine/event
        // teardown and before releasing the OS lock.
        if let Some(lease) = self.lease.as_ref() {
            let _ = lease.clear_discovery();
        }
        // Lease is deliberately released last: after listeners, engine
        // worker/SQLite writers and the event thread are all stopped.
        drop(self.lease.take());
    }

    fn build_snapshot(&mut self) -> Result<AppSnapshot, BridgeBackendError> {
        let ca_page_addr = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.ca_page_addr());
        let engine = self.engine.as_ref().ok_or_else(|| {
            BridgeBackendError::new(BackendErrorKind::Backend, "engine is not open")
        })?;
        let mut setup = match engine.query(Query::Setup).map_err(map_core_error)? {
            QueryResponse::Setup(setup) => setup,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected Setup response",
                ));
            }
        };
        apply_ca_page_addr(&mut setup, ca_page_addr);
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

        // D4: traffic rows are served by bounded typed TrafficQuery requests
        // (filtered + cursor-paginated) and live TrafficLive batches, never by
        // repeatedly loading the entire history in the global snapshot.
        let traffic: Vec<TrafficRow> = Vec::new();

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
                path: clean(&self.profile_path),
                ca_fingerprint_sha256: clean(
                    self.ca_fingerprint_sha256.as_deref().unwrap_or(""),
                ),
                notices: self
                    .profile_notices
                    .iter()
                    .map(|notice| clean(notice))
                    .collect(),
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
        let lan_ip = proxybot_engine::platform::lan_ip();
        let ca_page_bind = ca_page_bind_address(&lan_ip, options.ca_port);
        // 1. D2 ProfileLease must be acquired before any DB/CA/listener work.
        let lease =
            Arc::new(ProfileLease::acquire(data_dir).map_err(|error| map_profile_error(&error))?);
        let engine_resources = EngineResources {
            lease: Some(lease),
            engine: None,
            runtime: None,
            event_thread: None,
            event_rx: None,
            setup: build_setup(options, &lan_ip),
            profile_label: profile_label(data_dir),
            profile_path: data_dir.display().to_string(),
            ca_fingerprint_sha256: None,
            profile_notices: Vec::new(),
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
            .with_gateway_control(gateway_control_provider(data_dir.clone()))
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
        resources.engine = Some(engine);
        // Do not retain a second local Arc<Engine>: startup-failure shutdown
        // must be able to drop the engine's broadcast sender so the event
        // forwarder exits before `EngineResources::shutdown` joins it.

        // 3. Rules/passthrough files are inside the leased profile directory.
        // Both clients use the canonical shared `rules/apps.yaml`. A legacy
        // Desktop `rules/rules.yaml` in an older isolated profile is renamed
        // only when the canonical file is absent; if both exist the legacy
        // file is left untouched and reported, never silently merged.
        let (rules_path, rules_migration) =
            match proxybot_engine::rules::ensure_profile_rules(data_dir) {
                Ok(result) => result,
                Err(error) => {
                    resources.shutdown();
                    return Err(BridgeBackendError::new(
                        BackendErrorKind::Runtime,
                        format!("prepare shared rules file: {error}"),
                    ));
                }
            };
        if rules_migration.migrated_from_legacy {
            resources.profile_notices.push(format!(
                "legacy Desktop rules migrated to {}",
                rules_path.display()
            ));
        }
        if rules_migration.ignored_legacy {
            resources.profile_notices.push(format!(
                "legacy Desktop rules file {} was ignored; canonical shared rules remain {} (merge/remove manually)",
                data_dir
                    .join("rules")
                    .join(proxybot_engine::rules::LEGACY_DESKTOP_RULES_FILE)
                    .display(),
                rules_path.display()
            ));
        }
        resources
            .profile_notices
            .extend(proxybot_engine::platform::legacy_profile_warnings(data_dir));
        let rules = Arc::new(RwLock::new(Rules::load_or_default(&rules_path)));
        let passthrough_path = data_dir.join("rules").join("passthrough.txt");
        let passthrough = Arc::new(RwLock::new(load_passthrough(&passthrough_path)));

        // 4. Subscribe before starting capture listeners so worker events are
        // captured from the first request.
        let mut events_rx = resources
            .engine
            .as_ref()
            .expect("engine inserted immediately above")
            .subscribe();
        let (event_tx, event_rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
        let event_thread = match std::thread::Builder::new()
            .name("pb2-engine-events".into())
            .spawn(move || {
                loop {
                    match events_rx.blocking_recv() {
                        Ok(proxybot_core::EventEnvelope::Request { request }) => {
                            let row = Box::new(TrafficRow::from_summary(&request));
                            let event = BridgeBackendEvent::Traffic { row };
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
        let sink: Arc<dyn CaptureSink> = resources
            .engine
            .as_ref()
            .expect("engine inserted immediately above")
            .clone();
        let control: Arc<dyn EngineControl> = resources
            .engine
            .as_ref()
            .expect("engine inserted immediately above")
            .clone();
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
        let runtime_config = match ca_page_bind {
            Some(addr) => runtime_config.with_ca_page_bind(addr),
            None => runtime_config,
        };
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
            Ok(runtime) => {
                let ca_page_addr = runtime.ca_page_addr();
                resources.runtime = Some(runtime);
                apply_ca_page_addr(&mut resources.setup, ca_page_addr);
            }
            Err(message) => {
                resources.shutdown();
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Runtime,
                    format!("capture runtime start failed: {message}"),
                ));
            }
        }
        // 6. Publish non-sensitive discovery only after CA/listeners/engine are
        // ready, so a concurrent Lite/Desktop start can identify this Desktop
        // owner (and its public CA fingerprint) without touching profile data.
        let ca_fingerprint = {
            let runtime = resources
                .runtime
                .as_ref()
                .expect("runtime inserted immediately above");
            match proxybot_engine::runtime::ca::certificate_fingerprint_sha256(
                runtime.ca_cert_pem(),
            ) {
                Ok(fingerprint) => fingerprint,
                Err(error) => {
                    resources.shutdown();
                    return Err(BridgeBackendError::new(
                        BackendErrorKind::Runtime,
                        format!("compute CA fingerprint: {error:#}"),
                    ));
                }
            }
        };
        let ca_port = resources
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.ca_page_addr())
            .map(|addr| addr.port())
            .unwrap_or(0);
        let (bound_proxy_port, bound_transparent_port) = {
            let runtime = resources
                .runtime
                .as_ref()
                .expect("runtime inserted immediately above");
            (
                runtime.proxy_addr().port(),
                runtime.transparent_addr().port(),
            )
        };
        let mut capabilities = vec![
            ProfileCapability::Proxy,
            ProfileCapability::Transparent,
            ProfileCapability::TlsMitm,
        ];
        if ca_port != 0 {
            capabilities.push(ProfileCapability::DeviceCaPage);
        }
        let schema = resources
            .engine
            .as_ref()
            .expect("engine inserted immediately above")
            .schema_generation();
        let lease = resources
            .lease
            .clone()
            .expect("lease inserted immediately above");
        let metadata = ProfileMetadata::for_lease(
            &lease,
            APP_VERSION,
            schema,
            capabilities,
            ProfilePorts {
                proxy: bound_proxy_port,
                transparent: bound_transparent_port,
                web: 0,
                ca: ca_port,
            },
            "",
        )
        .with_client(ProfileClient::Desktop)
        .with_ca_fingerprint(ca_fingerprint.clone());
        if let Err(error) = lease.publish(metadata) {
            resources.shutdown();
            return Err(map_profile_error(&error));
        }
        resources.profile_path = lease.profile_dir().display().to_string();
        resources.ca_fingerprint_sha256 = Some(ca_fingerprint);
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

    fn traffic_query(
        &mut self,
        request: TrafficQueryRequest,
    ) -> Result<TrafficQueryData, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        let limit = request.limit.clamp(1, MAX_TRAFFIC_ENGINE_PAGE);
        let core_filter = request.filter.core_list_filter();
        let mut cursor = match request.cursor.as_deref() {
            Some(raw) => Some(PageCursor::parse(raw).ok_or_else(|| {
                BridgeBackendError::new(BackendErrorKind::Storage, "invalid cursor")
            })?),
            None => None,
        };
        if !request.filter.needs_post_filter() {
            let page = match engine
                .query(Query::ListRequests {
                    filter: core_filter,
                    limit,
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
            let rows: Vec<TrafficRow> = page
                .items
                .iter()
                .take(limit)
                .map(TrafficRow::from_summary)
                .collect();
            return Ok(TrafficQueryData {
                rows,
                next_cursor: page.next_cursor,
                total: page.total.max(0) as u64,
                total_exact: true,
                scan_limited: false,
            });
        }
        // Path-only D4 narrowing extension: engine q=path is a superset of
        // path-matching rows; scan bounded engine pages and post-filter with
        // the shared core predicate + path/q checks. Cursor never skips rows.
        let mut rows = Vec::new();
        let mut total;
        let next_cursor;
        let mut scanned = 0usize;
        let mut scan_limited = false;
        'outer: loop {
            let page = match engine
                .query(Query::ListRequests {
                    filter: core_filter.clone(),
                    limit,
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
            total = page.total.max(0) as u64;
            let page_next = page.next_cursor.clone();
            let item_count = page.items.len();
            for (index, summary) in page.items.iter().enumerate() {
                scanned += 1;
                let row = TrafficRow::from_summary(summary);
                if !request.filter.matches_row(&row) {
                    continue;
                }
                let row_cursor = cursor_from_row(&row).map(|value| value.encode());
                rows.push(row);
                if rows.len() >= limit {
                    next_cursor = if index + 1 < item_count {
                        row_cursor
                    } else {
                        page_next.clone()
                    };
                    break 'outer;
                }
            }
            if item_count == 0 || page_next.is_none() {
                next_cursor = None;
                break;
            }
            if scanned >= MAX_TRAFFIC_SCAN_ROWS {
                scan_limited = true;
                next_cursor = page_next;
                break;
            }
            cursor = match page_next.as_deref().and_then(PageCursor::parse) {
                Some(parsed) => Some(parsed),
                None => {
                    next_cursor = None;
                    break;
                }
            };
        }
        Ok(TrafficQueryData {
            rows,
            next_cursor,
            total,
            total_exact: false,
            scan_limited,
        })
    }

    fn traffic_detail(
        &mut self,
        request: TrafficDetailRequest,
    ) -> Result<Option<TrafficDetailView>, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        let id = request.id.min(i64::MAX as u64) as i64;
        let detail = match engine
            .query(Query::RequestDetail { id })
            .map_err(map_core_error)?
        {
            QueryResponse::Request(Some(detail)) => detail,
            QueryResponse::Request(None) => return Ok(None),
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected RequestDetail response",
                ));
            }
        };
        let tls_hosts = match engine.query(Query::TlsHosts).map_err(map_core_error)? {
            QueryResponse::TlsHosts(hosts) => hosts,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected TlsHosts response",
                ));
            }
        };
        let ws_hosts = match engine.query(Query::WsHosts).map_err(map_core_error)? {
            QueryResponse::WsHosts(hosts) => hosts,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected WsHosts response",
                ));
            }
        };
        let ws_frames = if detail.summary.host.is_empty() {
            Vec::new()
        } else {
            match engine
                .query(Query::WsFrames {
                    host: detail.summary.host.clone(),
                    limit: DETAIL_WS_FRAME_LIMIT,
                })
                .map_err(map_core_error)?
            {
                QueryResponse::WsFrames(frames) => frames,
                _ => Vec::new(),
            }
        };
        Ok(Some(TrafficDetailView::from_engine(
            &detail, &tls_hosts, &ws_hosts, &ws_frames,
        )))
    }

    fn traffic_export(
        &mut self,
        request: TrafficExportRequest,
    ) -> Result<TrafficExportResult, BridgeBackendError> {
        if request.filter.needs_post_filter() {
            return Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "path post-filter cannot be represented by the Engine/Lite HAR ListFilter; clear the path filter or use q search",
            ));
        }
        if request.limit == Some(0) {
            return Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "limit must be positive",
            ));
        }
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        let core_filter = request.filter.core_list_filter();
        let mut writer = BoundedVecWriter::new(HAR_EXPORT_MAX_BYTES);
        let metadata = engine
            .write_har(&core_filter, request.limit, &mut writer)
            .map_err(|error| {
                let message = error.to_string();
                if message.contains("bounded limit") {
                    BridgeBackendError::new(
                        BackendErrorKind::Backend,
                        format!("HAR export exceeds bounded limit of {HAR_EXPORT_MAX_BYTES} bytes"),
                    )
                } else {
                    map_core_error(error)
                }
            })?;
        let content = String::from_utf8(writer.bytes).map_err(|_| {
            BridgeBackendError::new(BackendErrorKind::Backend, "HAR export was not valid UTF-8")
        })?;
        let bytes = content.len();
        Ok(TrafficExportResult {
            format: "har".into(),
            content,
            bytes,
            summary: export_summary_from_metadata(&metadata),
        })
    }

    fn d5_device(&mut self, request: D5DeviceRequest) -> Result<D5DeviceData, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        match request {
            D5DeviceRequest::List => {
                let devices = match engine.query(Query::ListDevices).map_err(map_core_error)? {
                    QueryResponse::Devices(devices) => {
                        devices.into_iter().map(clean_device_record).collect()
                    }
                    _ => {
                        return Err(BridgeBackendError::new(
                            BackendErrorKind::Backend,
                            "engine returned unexpected ListDevices response",
                        ));
                    }
                };
                let sources = match engine.query(Query::Sources).map_err(map_core_error)? {
                    QueryResponse::Sources(sources) => clean_source_groups(sources),
                    _ => {
                        return Err(BridgeBackendError::new(
                            BackendErrorKind::Backend,
                            "engine returned unexpected Sources response",
                        ));
                    }
                };
                Ok(D5DeviceData::List { devices, sources })
            }
            D5DeviceRequest::Detail { device_id } => match engine
                .query(Query::Device {
                    device_id: clean(&device_id),
                })
                .map_err(map_core_error)?
            {
                QueryResponse::Device(device) => {
                    Ok(D5DeviceData::Detail(device.map(clean_device_record)))
                }
                _ => Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected Device response",
                )),
            },
            D5DeviceRequest::Execute(command) => {
                let is_revoke = matches!(command, D5DeviceCommand::Revoke { .. });
                let command = match command {
                    D5DeviceCommand::Rename {
                        device_id,
                        display_name,
                        notes,
                    } => Command::RenameDevice {
                        device_id,
                        display_name,
                        notes,
                    },
                    D5DeviceCommand::Revoke { device_id } => Command::RevokeDevice { device_id },
                    D5DeviceCommand::Delete { device_id } => Command::DeleteDevice { device_id },
                };
                let outcome = match engine.execute(command).map_err(map_core_error)? {
                    CommandResult::Device(record) => {
                        let record = clean_device_record(*record);
                        if is_revoke {
                            D5DeviceCommandOutcome::Revoked(record)
                        } else {
                            D5DeviceCommandOutcome::Renamed(record)
                        }
                    }
                    CommandResult::DeviceDeleted(deleted) => D5DeviceCommandOutcome::Deleted {
                        device_id: clean(&deleted.device_id),
                        deleted: deleted.deleted,
                    },
                    _ => {
                        return Err(BridgeBackendError::new(
                            BackendErrorKind::Backend,
                            "engine returned unexpected device command result",
                        ));
                    }
                };
                Ok(D5DeviceData::Command(outcome))
            }
        }
    }

    fn d5_gateway_status(&mut self) -> Result<Option<GatewayUiStatus>, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        match engine.query(Query::GatewayStatus).map_err(map_core_error)? {
            QueryResponse::GatewayStatus(status) => Ok(Some(clean_gateway_status(status))),
            _ => Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "engine returned unexpected GatewayStatus response",
            )),
        }
    }

    fn d5_gateway_doctor(
        &mut self,
        transport: TransportId,
    ) -> Result<GatewayDoctorReport, BridgeBackendError> {
        self.ensure_open()?;
        #[cfg(target_os = "macos")]
        {
            let singbox = std::env::var_os("PROXYBOT_SINGBOX_PROGRAM").map(PathBuf::from);
            let request = gateway_doctor_request(&self.options.data_dir, transport, singbox);
            let report = proxybot_engine::gateway::doctor::compatibility_doctor(&request);
            Ok(map_doctor_report(report))
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = transport;
            Err(BridgeBackendError::new(
                BackendErrorKind::Backend,
                "Gateway doctor is unsupported on this platform",
            ))
        }
    }

    fn d5_gateway_control(
        &mut self,
        request: GatewayControlRequest,
    ) -> Result<GatewayControlOutcome, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        let outcome = engine.control_gateway(request).map_err(map_core_error)?;
        Ok(clean_gateway_control_outcome(outcome))
    }

    fn d5_setup(&mut self) -> Result<Option<D5SetupData>, BridgeBackendError> {
        self.ensure_open()?;
        let engine = self
            .inner
            .as_ref()
            .and_then(|resources| resources.engine.clone())
            .ok_or_else(|| BridgeBackendError::new(BackendErrorKind::Backend, "engine not open"))?;
        let setup = match engine.query(Query::Setup).map_err(map_core_error)? {
            QueryResponse::Setup(setup) => setup,
            _ => {
                return Err(BridgeBackendError::new(
                    BackendErrorKind::Backend,
                    "engine returned unexpected Setup response",
                ));
            }
        };
        let mut setup = setup;
        let ca_page_addr = self
            .inner
            .as_ref()
            .and_then(|resources| resources.runtime.as_ref())
            .and_then(|runtime| runtime.ca_page_addr());
        apply_ca_page_addr(&mut setup, ca_page_addr);
        let ca_certificate = std::fs::read_to_string(self.options.data_dir.join("ca.pem"))
            .ok()
            .map(|pem| CaCertificate { pem });
        let admin = GatewayPeerAdmin::new(
            self.options.data_dir.join("wireguard").join("peers.json"),
            WireGuardServerConfig::default(),
        );
        let peers = match admin
            .execute(PeerAdminCommand::List, None, false)
            .map_err(map_peer_admin_error)?
        {
            PeerAdminResponse::Peers(peers) => peers,
            _ => Vec::new(),
        };
        Ok(Some(D5SetupData {
            setup: clean_setup_info(setup),
            ca_certificate,
            peers: peers.into_iter().map(clean_peer_summary).collect(),
        }))
    }

    fn d5_peer_admin(
        &mut self,
        command: PeerAdminCommand,
        confirmed: bool,
    ) -> Result<PeerAdminResponse, BridgeBackendError> {
        self.ensure_open()?;
        let admin = GatewayPeerAdmin::new(
            self.options.data_dir.join("wireguard").join("peers.json"),
            WireGuardServerConfig::default(),
        );
        let lan_ip = self
            .inner
            .as_ref()
            .map(|resources| resources.setup.lan_ip.clone())
            .filter(|value| !value.is_empty());
        match admin
            .execute(command, lan_ip.as_deref(), confirmed)
            .map_err(map_peer_admin_error)?
        {
            PeerAdminResponse::Peers(peers) => Ok(PeerAdminResponse::Peers(
                peers.into_iter().map(clean_peer_summary).collect(),
            )),
            PeerAdminResponse::Peer(peer) => Ok(PeerAdminResponse::Peer(clean_peer_summary(peer))),
            PeerAdminResponse::Delivery(delivery) => Ok(PeerAdminResponse::Delivery(delivery)),
            PeerAdminResponse::ServerRotation(rotation) => {
                Ok(PeerAdminResponse::ServerRotation(rotation))
            }
            PeerAdminResponse::EndpointHints(hints) => Ok(PeerAdminResponse::EndpointHints(hints)),
        }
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

fn ca_page_bind_address(lan_raw: &str, ca_port: u16) -> Option<SocketAddr> {
    if ca_port == 0 {
        return None;
    }
    let ip: IpAddr = usable_lan_ip(lan_raw)?.parse().ok()?;
    Some(SocketAddr::new(ip, ca_port))
}

fn apply_ca_page_addr(setup: &mut SetupInfo, bound: Option<SocketAddr>) {
    match bound {
        Some(addr) => {
            setup.ca_port = addr.port();
            setup.ca_url = format!("http://{addr}/ca.crt");
            setup.ca_page_url = format!("http://{addr}/");
        }
        None => {
            setup.ca_port = 0;
            setup.ca_url.clear();
            setup.ca_page_url.clear();
        }
    }
}

fn build_setup(options: &EngineBackendOptions, lan_ip: &str) -> SetupInfo {
    let data_dir = options.data_dir.display().to_string();
    SetupInfo {
        platform: std::env::consts::OS.into(),
        data_dir,
        passthrough_path: proxybot_engine::platform::passthrough_path(&options.data_dir)
            .display()
            .to_string(),
        gateway_supported: cfg!(target_os = "macos"),
        lan_ip: lan_ip.to_string(),
        quic_policy: "allow".into(),
        proxy_port: options.proxy_listen.port(),
        transparent_port: options.transparent_listen.port(),
        web_port: options.web_port,
        ca_port: 0,
        ca_url: String::new(),
        ca_page_url: String::new(),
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

#[cfg(target_os = "macos")]
fn gateway_doctor_request(
    data_dir: &Path,
    transport: TransportId,
    singbox: Option<PathBuf>,
) -> proxybot_engine::gateway::doctor::CompatibilityDoctorRequest {
    proxybot_engine::gateway::doctor::CompatibilityDoctorRequest {
        transport: Some(transport),
        singbox,
        tun: "utun6".into(),
        wireguard_state: Some(data_dir.join("wireguard").join("peers.json")),
        block_quic: false,
    }
}

#[cfg(target_os = "macos")]
fn map_doctor_status(
    status: proxybot_engine::gateway::doctor::DoctorStatus,
) -> GatewayDoctorStatus {
    use proxybot_engine::gateway::doctor::DoctorStatus as EngineStatus;
    match status {
        EngineStatus::Info => GatewayDoctorStatus::Info,
        EngineStatus::Ok => GatewayDoctorStatus::Ok,
        EngineStatus::Warning => GatewayDoctorStatus::Warning,
        EngineStatus::Unknown => GatewayDoctorStatus::Unknown,
        EngineStatus::Blocked => GatewayDoctorStatus::Blocked,
    }
}

#[cfg(target_os = "macos")]
fn map_doctor_report(
    report: proxybot_engine::gateway::doctor::CompatibilityDoctorReport,
) -> GatewayDoctorReport {
    GatewayDoctorReport {
        schema_version: report.schema_version,
        platform: clean(&report.platform),
        default_transport: report.default_transport,
        effective_transport: report.effective_transport,
        selection_source: clean(report.selection_source.as_str()),
        block_quic: report.block_quic,
        checks: report
            .checks
            .into_iter()
            .map(|check| GatewayDoctorCheck {
                id: clean(&check.id),
                title: clean(&check.title),
                status: map_doctor_status(check.status),
                detail: clean(&check.detail),
                hint: check.hint.map(|hint| clean(&hint)),
            })
            .collect(),
        overall: map_doctor_status(report.overall),
    }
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

fn map_peer_admin_error(error: PeerAdminError) -> BridgeBackendError {
    BridgeBackendError::new(BackendErrorKind::Backend, error.to_string())
}

fn clean_device_record(mut record: DeviceRecord) -> DeviceRecord {
    record.device_id = clean(&record.device_id);
    record.display_name = clean(&record.display_name);
    record.notes = clean(&record.notes);
    record.identity_source = clean(&record.identity_source);
    record.confidence = clean(&record.confidence);
    record.public_key = record.public_key.map(|value| clean(&value));
    record.network = record.network.map(|value| clean(&value));
    record.instance_id = record.instance_id.map(|value| clean(&value));
    record
}

fn clean_source_groups(mut groups: SourceGroups) -> SourceGroups {
    for source in &mut groups.sources {
        source.client_ip = source.client_ip.as_deref().map(clean);
        source.source_type = clean(&source.source_type);
        source.identity_source = clean(&source.identity_source);
        source.confidence = clean(&source.confidence);
        source.device_id = source.device_id.as_deref().map(clean);
    }
    groups
}

fn clean_setup_info(mut setup: SetupInfo) -> SetupInfo {
    setup.platform = clean(&setup.platform);
    setup.data_dir = clean(&setup.data_dir);
    setup.passthrough_path = clean(&setup.passthrough_path);
    setup.lan_ip = clean(&setup.lan_ip);
    setup.quic_policy = clean(&setup.quic_policy);
    setup.ca_url = clean(&setup.ca_url);
    setup.ca_page_url = clean(&setup.ca_page_url);
    setup
}

fn clean_peer_summary(mut peer: PeerSummary) -> PeerSummary {
    peer.id = clean(&peer.id);
    peer.name = clean(&peer.name);
    peer.public_key = peer.public_key.map(|value| clean(&value));
    peer.issued_endpoint = clean(&peer.issued_endpoint);
    peer
}

fn clean_gateway_status(mut status: GatewayUiStatus) -> GatewayUiStatus {
    status.source = clean(&status.source);
    status.transport = status.transport.as_deref().map(clean);
    status.health = clean(&status.health);
    status.listen_endpoint = status.listen_endpoint.as_deref().map(clean);
    status.error = status.error.as_deref().map(clean);
    status.recovery.status = clean(&status.recovery.status);
    status.recovery.errors = status
        .recovery
        .errors
        .iter()
        .map(|value| clean(value))
        .collect();
    for entry in &mut status.timeline {
        entry.kind = clean(&entry.kind);
        entry.detail = clean(&entry.detail);
    }
    for peer in &mut status.peers {
        peer.transport = clean(&peer.transport);
        peer.identity = clean(&peer.identity);
        peer.transport_peer_id = peer.transport_peer_id.as_deref().map(clean);
        peer.tunnel_addr = peer.tunnel_addr.as_deref().map(clean);
        peer.source_ip = peer.source_ip.as_deref().map(clean);
        peer.display_name = peer.display_name.as_deref().map(clean);
        peer.last_error = peer.last_error.as_deref().map(clean);
    }
    if let Some(traffic) = &mut status.traffic {
        traffic.counters_status = clean(&traffic.counters_status);
    }
    status
}

fn clean_gateway_control_outcome(mut outcome: GatewayControlOutcome) -> GatewayControlOutcome {
    match &mut outcome {
        GatewayControlOutcome::Started {
            instance_id,
            warnings,
            ..
        } => {
            *instance_id = instance_id.as_deref().map(clean);
            *warnings = warnings.iter().map(|value| clean(value)).collect();
        }
        GatewayControlOutcome::Stopped { warnings, .. } => {
            *warnings = warnings.iter().map(|value| clean(value)).collect();
        }
    }
    outcome
}

#[cfg(target_os = "macos")]
fn wireguard_options_for_profile(
    data_dir: &Path,
) -> proxybot_engine::gateway::transport::WireGuardOptions {
    proxybot_engine::gateway::transport::WireGuardOptions {
        state_path: data_dir.join("wireguard").join("peers.json"),
        ..proxybot_engine::gateway::transport::WireGuardOptions::default()
    }
}

#[cfg(target_os = "macos")]
fn gateway_control_provider(data_dir: PathBuf) -> proxybot_engine::GatewayControlProvider {
    use proxybot_engine::gateway::run::{
        self, GatewayStartOutcome, GatewayStopOutcome, StartOptions,
    };
    use proxybot_engine::gateway::wireguard_daemon::{self, WireGuardStopOutcome};

    Arc::new(move |request: GatewayControlRequest| {
        let host_program =
            gateway_host_program().ok_or_else(gateway_host_program_unavailable_error)?;
        match (request.action, request.transport) {
            (GatewayControlAction::Start, TransportId::SingBox) => {
                let options = StartOptions {
                    host_program: host_program.clone(),
                    block_quic: false,
                    singbox: std::env::var_os("PROXYBOT_SINGBOX_PROGRAM").map(PathBuf::from),
                    tun: "utun6".into(),
                    client_ip: None,
                    devices: None,
                };
                let outcome = run::start(options)
                    .map_err(|error| singbox_control_failure("start", &host_program, &error))?;
                Ok(match outcome {
                    GatewayStartOutcome::Started {
                        instance_id,
                        supervisor_pid,
                        warnings,
                        ..
                    } => GatewayControlOutcome::Started {
                        transport: TransportId::SingBox,
                        instance_id: Some(instance_id),
                        supervisor_pid: Some(supervisor_pid),
                        delegated_to_launchd: false,
                        warnings,
                    },
                    GatewayStartOutcome::DelegatedToLaunchd {
                        instance_id,
                        warnings,
                    } => GatewayControlOutcome::Started {
                        transport: TransportId::SingBox,
                        instance_id,
                        supervisor_pid: None,
                        delegated_to_launchd: true,
                        warnings,
                    },
                })
            }
            (GatewayControlAction::Start, TransportId::WireGuard) => {
                let options = wireguard_options_for_profile(&data_dir);
                let outcome = wireguard_daemon::start_detached_in_profile(
                    &host_program,
                    options,
                    &TrafficPolicy::default(),
                    &data_dir,
                )
                .map_err(|error| wireguard_control_failure("start", &host_program, &error))?;
                Ok(GatewayControlOutcome::Started {
                    transport: TransportId::WireGuard,
                    instance_id: Some(outcome.instance_id),
                    supervisor_pid: Some(outcome.pid),
                    delegated_to_launchd: false,
                    warnings: Vec::new(),
                })
            }
            (GatewayControlAction::Stop, TransportId::SingBox) => {
                let outcome = run::stop()
                    .map_err(|error| singbox_control_failure("stop", &host_program, &error))?;
                let (already_stopped, stale_recovery) = match outcome {
                    GatewayStopOutcome::NotRunning | GatewayStopOutcome::AlreadyStopped => {
                        (true, false)
                    }
                    GatewayStopOutcome::Stopped { stale_recovery } => (false, stale_recovery),
                };
                Ok(GatewayControlOutcome::Stopped {
                    transport: TransportId::SingBox,
                    already_stopped,
                    stale_recovery,
                    warnings: Vec::new(),
                })
            }
            (GatewayControlAction::Stop, TransportId::WireGuard) => {
                let outcome = wireguard_daemon::stop_detached_in_profile(&data_dir)
                    .map_err(|error| wireguard_control_failure("stop", &host_program, &error))?;
                let (already_stopped, stale_recovery) = match outcome {
                    WireGuardStopOutcome::NotRunning => (true, false),
                    WireGuardStopOutcome::StaleOrUnowned => (true, true),
                    WireGuardStopOutcome::Stopped => (false, false),
                };
                Ok(GatewayControlOutcome::Stopped {
                    transport: TransportId::WireGuard,
                    already_stopped,
                    stale_recovery,
                    warnings: Vec::new(),
                })
            }
        }
    })
}

#[cfg(target_os = "macos")]
const GATEWAY_HOST_PROGRAM_ENV: &str = "PROXYBOT_GATEWAY_HOST_PROGRAM";
#[cfg(target_os = "macos")]
const BUNDLED_GATEWAY_HOST_PROGRAM: &str = "Resources/bin/proxybot";

#[cfg(target_os = "macos")]
fn gateway_host_program_is_usable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_file()
        && path
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

/// A packaged Desktop executable lives at
/// `ProxyBot.app/Contents/MacOS/ProxyBot`; the bundled Lite CLI sidecar lives
/// beside it at `ProxyBot.app/Contents/Resources/bin/proxybot`.
#[cfg(target_os = "macos")]
fn bundled_gateway_host_program_from_exe(exe: &Path) -> Option<PathBuf> {
    Some(exe.parent()?.parent()?.join("Resources/bin/proxybot"))
}

#[cfg(target_os = "macos")]
fn bundled_gateway_host_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    bundled_gateway_host_program_from_exe(&exe)
}

/// Resolution order for Gateway control host programs:
/// 1. a usable explicit `PROXYBOT_GATEWAY_HOST_PROGRAM` override;
/// 2. the usable bundled `Resources/bin/proxybot` beside the Desktop app.
#[cfg(target_os = "macos")]
fn resolve_gateway_host_program(
    env_override: Option<&std::ffi::OsStr>,
    bundled: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = env_override
        .map(PathBuf::from)
        .filter(|path| gateway_host_program_is_usable(path))
    {
        return Some(path);
    }
    bundled
        .filter(|path| gateway_host_program_is_usable(path))
        .map(Path::to_path_buf)
}

#[cfg(target_os = "macos")]
fn gateway_host_program() -> Option<PathBuf> {
    let env_override = std::env::var_os(GATEWAY_HOST_PROGRAM_ENV);
    let bundled = bundled_gateway_host_program();
    resolve_gateway_host_program(env_override.as_deref(), bundled.as_deref())
}

#[cfg(target_os = "macos")]
fn gateway_host_program_unavailable_error() -> CoreError {
    CoreError::Unsupported {
        feature: format!(
            "gateway_control: gateway host program is not configured or executable; set \
             {GATEWAY_HOST_PROGRAM_ENV} to an executable proxybot CLI or use a packaged \
             ProxyBot.app that bundles {BUNDLED_GATEWAY_HOST_PROGRAM}"
        ),
    }
}

#[cfg(target_os = "macos")]
fn singbox_control_failure(
    action: &str,
    _host_program: &Path,
    error: impl std::fmt::Display,
) -> CoreError {
    let details = error.to_string();
    if details.contains("requires root") {
        let message = if action == "start" {
            "SingBox root + sing-box: set PROXYBOT_SINGBOX_PROGRAM; \
             sudo run bundled CLI gateway start."
                .to_string()
        } else {
            "SingBox stop needs root; sudo run bundled CLI gateway stop.".to_string()
        };
        return CoreError::Internal { message };
    }
    if action == "start"
        && (details.contains("sing-box not found") || details.contains("sing-box binary not found"))
    {
        return CoreError::Internal {
            message: "SingBox needs external sing-box; set PROXYBOT_SINGBOX_PROGRAM \
                      (then sudo run bundled CLI gateway start)."
                .to_string(),
        };
    }
    if action == "start" && details.contains("not listening on 127.0.0.1:8088") {
        return CoreError::Internal {
            message: "SingBox needs ProxyBot proxy on 127.0.0.1:8088; start ProxyBot first."
                .to_string(),
        };
    }
    CoreError::Internal {
        message: format!("gateway_control {action} failed: {details}"),
    }
}

#[cfg(target_os = "macos")]
fn wireguard_control_failure(
    action: &str,
    _host_program: &Path,
    error: impl std::fmt::Display,
) -> CoreError {
    let details = error.to_string();
    if details.contains("WireGuard peer state not initialized") {
        return CoreError::Internal {
            message: "WireGuard peer state not initialized; add a peer in Setup \
                      (or run bundled CLI gateway peer add)."
                .to_string(),
        };
    }
    CoreError::Internal {
        message: format!("gateway_control {action} failed: {details}"),
    }
}

#[cfg(not(target_os = "macos"))]
fn gateway_control_provider(_data_dir: PathBuf) -> proxybot_engine::GatewayControlProvider {
    Arc::new(|_request: GatewayControlRequest| {
        Err(CoreError::Unsupported {
            feature: "gateway_control: unsupported on this platform".into(),
        })
    })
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

#[cfg(all(test, target_os = "macos"))]
mod gateway_host_resolution_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-min53-{label}-{}-{}",
                std::process::id(),
                NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create test temp dir");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_program(path: &Path, mode: u32) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, b"#!/bin/sh\nexit 0\n").expect("write test host program");
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set test mode");
    }

    #[test]
    fn resolver_prefers_usable_env_then_bundled_program() {
        let root = TempDir::new("resolver");
        let env_program = root.0.join("override-proxybot");
        let bundled = root.0.join("ProxyBot.app/Contents/Resources/bin/proxybot");
        write_program(&env_program, 0o755);
        write_program(&bundled, 0o755);

        // A usable explicit override wins even when the bundled sidecar exists.
        assert_eq!(
            resolve_gateway_host_program(Some(env_program.as_os_str()), Some(&bundled)),
            Some(env_program.clone())
        );
        // No override (or an invalid override) falls back to the bundled sidecar.
        assert_eq!(
            resolve_gateway_host_program(None, Some(&bundled)),
            Some(bundled.clone())
        );
        let missing = root.0.join("missing-proxybot");
        assert_eq!(
            resolve_gateway_host_program(Some(missing.as_os_str()), Some(&bundled)),
            Some(bundled.clone())
        );
        let non_executable = root.0.join("non-executable-proxybot");
        write_program(&non_executable, 0o644);
        assert_eq!(
            resolve_gateway_host_program(Some(non_executable.as_os_str()), Some(&bundled)),
            Some(bundled.clone())
        );
        // A directory is not a usable host program.
        assert_eq!(
            resolve_gateway_host_program(Some(root.0.as_os_str()), Some(&bundled)),
            Some(bundled.clone())
        );
        // Without any usable program the resolver returns no host.
        fs::remove_file(&bundled).expect("remove bundled fixture");
        assert_eq!(
            resolve_gateway_host_program(Some(missing.as_os_str()), Some(&bundled)),
            None
        );
        assert_eq!(resolve_gateway_host_program(None, None), None);
    }

    #[test]
    fn bundled_program_path_is_derived_from_packaged_executable() {
        assert_eq!(
            bundled_gateway_host_program_from_exe(Path::new(
                "/Applications/ProxyBot.app/Contents/MacOS/ProxyBot"
            )),
            Some(PathBuf::from(
                "/Applications/ProxyBot.app/Contents/Resources/bin/proxybot"
            ))
        );
        assert_eq!(
            bundled_gateway_host_program_from_exe(Path::new("/ProxyBot")),
            None
        );
    }

    #[test]
    fn gateway_doctor_request_uses_profile_state_and_explicit_singbox_only() {
        let profile_a = Path::new("/tmp/min69-profile-a");
        let profile_b = Path::new("/tmp/min69-profile-b");
        let singbox = PathBuf::from("/opt/homebrew/bin/sing-box");
        let req_a = gateway_doctor_request(profile_a, TransportId::SingBox, Some(singbox.clone()));
        assert_eq!(req_a.transport, Some(TransportId::SingBox));
        assert_eq!(req_a.singbox, Some(singbox));
        assert_eq!(
            req_a.wireguard_state,
            Some(profile_a.join("wireguard").join("peers.json"))
        );
        assert_eq!(req_a.tun, "utun6");
        assert!(!req_a.block_quic);
        let req_b = gateway_doctor_request(profile_b, TransportId::WireGuard, None);
        assert_eq!(req_b.transport, Some(TransportId::WireGuard));
        assert_eq!(req_b.singbox, None);
        assert_eq!(
            req_b.wireguard_state,
            Some(profile_b.join("wireguard").join("peers.json"))
        );
        assert_ne!(req_a.wireguard_state, req_b.wireguard_state);
    }

    #[test]
    fn doctor_report_mapping_preserves_engine_statuses_and_redacts_text() {
        use proxybot_engine::gateway::doctor::{
            CompatibilityCheck, CompatibilityDoctorReport, DoctorSelectionSource, DoctorStatus,
        };
        let engine_report = CompatibilityDoctorReport {
            schema_version: 1,
            platform: "macos".into(),
            default_transport: TransportId::SingBox,
            effective_transport: TransportId::SingBox,
            selection_source: DoctorSelectionSource::Explicit,
            block_quic: false,
            checks: vec![
                CompatibilityCheck {
                    id: "privileges".into(),
                    title: "root privilege".into(),
                    status: DoctorStatus::Blocked,
                    detail: "failed token=SECRET_TOKEN_VALUE".into(),
                    hint: Some("set authorization: Bearer SECRET_BEARER_VALUE".into()),
                },
                CompatibilityCheck {
                    id: "singbox_version_compatibility".into(),
                    title: "sing-box version".into(),
                    status: DoctorStatus::Unknown,
                    detail: "not verified".into(),
                    hint: None,
                },
                CompatibilityCheck {
                    id: "launchd_service".into(),
                    title: "LaunchDaemon".into(),
                    status: DoctorStatus::Warning,
                    detail: "installed".into(),
                    hint: None,
                },
                CompatibilityCheck {
                    id: "external_singbox_binary".into(),
                    title: "external sing-box".into(),
                    status: DoctorStatus::Ok,
                    detail: "present".into(),
                    hint: None,
                },
                CompatibilityCheck {
                    id: "backend_selection".into(),
                    title: "selection".into(),
                    status: DoctorStatus::Info,
                    detail: "explicit".into(),
                    hint: None,
                },
            ],
            overall: DoctorStatus::Blocked,
        };
        let mapped = map_doctor_report(engine_report);
        assert_eq!(mapped.overall, GatewayDoctorStatus::Blocked);
        assert_eq!(mapped.overall_label(), "BLOCKED");
        assert_eq!(mapped.effective_transport, TransportId::SingBox);
        assert_eq!(mapped.selection_source, "explicit");
        assert_eq!(
            mapped
                .checks
                .iter()
                .map(|check| check.status.label())
                .collect::<Vec<_>>(),
            vec!["BLOCKED", "UNKNOWN", "WARN", "OK", "INFO"]
        );
        assert!(mapped.checks[0].detail.contains("[REDACTED]"));
        assert!(!mapped.checks[0].detail.contains("SECRET_TOKEN_VALUE"));
        let hint = mapped.checks[0].hint.as_deref().unwrap();
        assert!(!hint.contains("SECRET_BEARER_VALUE"));
        let debug = format!("{mapped:?}");
        assert!(!debug.contains("SECRET_TOKEN_VALUE"));
        assert!(!debug.contains("SECRET_BEARER_VALUE"));
        assert!(!mapped.is_ready());
        assert!(!mapped.summary().contains("overall=OK"));
    }

    #[test]
    fn wireguard_options_use_the_resolved_profile_state_path() {
        let profile_a = Path::new("/tmp/min55-profile-a");
        let profile_b = Path::new("/tmp/min55-profile-b");
        let options_a = wireguard_options_for_profile(profile_a);
        let options_b = wireguard_options_for_profile(profile_b);
        assert_eq!(
            options_a.state_path,
            profile_a.join("wireguard").join("peers.json")
        );
        assert_eq!(
            options_b.state_path,
            profile_b.join("wireguard").join("peers.json")
        );
        assert_ne!(options_a.state_path, options_b.state_path);
    }

    #[test]
    fn ca_page_binding_and_setup_only_report_a_real_listener() {
        assert_eq!(
            ca_page_bind_address("192.168.3.207", 18090),
            Some(([192, 168, 3, 207], 18090).into())
        );
        assert_eq!(
            ca_page_bind_address("192.0.2.10", 18090),
            Some(([192, 0, 2, 10], 18090).into())
        );
        assert_eq!(ca_page_bind_address("127.0.0.1", 18090), None);
        assert_eq!(ca_page_bind_address("198.18.0.1", 18090), None);
        assert_eq!(ca_page_bind_address("169.254.1.2", 18090), None);
        assert_eq!(ca_page_bind_address("192.168.3.207", 0), None);
        assert_eq!(ca_page_bind_address("", 18090), None);

        let options = EngineBackendOptions::new(
            PathBuf::from("/tmp/min65-profile"),
            8088,
            8089,
            0,
            18090,
            false,
            0,
        );
        let mut setup = build_setup(&options, "192.168.3.207");
        // Before a listener is confirmed, the setup must not claim a CA URL.
        assert_eq!(setup.ca_port, 0);
        assert!(setup.ca_url.is_empty());
        assert!(setup.ca_page_url.is_empty());

        apply_ca_page_addr(&mut setup, ca_page_bind_address("192.168.3.207", 18090));
        assert_eq!(setup.ca_port, 18090);
        assert_eq!(setup.ca_url, "http://192.168.3.207:18090/ca.crt");
        assert_eq!(setup.ca_page_url, "http://192.168.3.207:18090/");

        apply_ca_page_addr(&mut setup, None);
        assert_eq!(setup.ca_port, 0);
        assert!(setup.ca_url.is_empty());
        assert!(setup.ca_page_url.is_empty());
    }

    #[test]
    fn missing_host_error_is_diagnostic_and_command_failures_are_actionable() {
        let missing = gateway_host_program_unavailable_error();
        let text = missing.to_string();
        assert!(matches!(missing, CoreError::Unsupported { .. }));
        assert!(text.contains("gateway host program is not configured"));
        assert!(text.contains("PROXYBOT_GATEWAY_HOST_PROGRAM"));
        assert!(text.contains("Resources/bin/proxybot"));

        let host = Path::new("/Applications/ProxyBot.app/Contents/Resources/bin/proxybot");
        let root_error = singbox_control_failure(
            "start",
            host,
            "gateway start requires root: sudo proxybot gateway start",
        );
        assert!(matches!(root_error, CoreError::Internal { .. }));
        let root_text = root_error.to_string();
        assert!(root_text.contains("SingBox root + sing-box"));
        assert!(root_text.contains("set PROXYBOT_SINGBOX_PROGRAM"));
        assert!(root_text.contains("sudo run bundled CLI gateway start"));
        assert!(!root_text.contains("gateway host program is not configured"));

        let missing_singbox = singbox_control_failure(
            "start",
            host,
            "sing-box not found. Pass --singbox <path> or set PROXYBOT_SINGBOX_BIN",
        )
        .to_string();
        assert!(missing_singbox.contains("SingBox needs external sing-box"));
        assert!(missing_singbox.contains("PROXYBOT_SINGBOX_PROGRAM"));
        assert!(missing_singbox.contains("sudo run bundled CLI gateway start"));
        assert!(!missing_singbox.contains("gateway host program is not configured"));

        let stop_root = singbox_control_failure(
            "stop",
            host,
            "gateway stop requires root: sudo proxybot gateway stop",
        )
        .to_string();
        assert!(stop_root.contains("SingBox stop needs root"));
        assert!(stop_root.contains("sudo run bundled CLI gateway stop"));

        let wireguard = wireguard_control_failure(
            "stop",
            host,
            "gateway stop failed: stale state cannot be verified",
        )
        .to_string();
        assert!(wireguard.contains("gateway_control stop failed"));
        assert!(wireguard.contains("stale state cannot be verified"));

        let no_peer = wireguard_control_failure(
            "start",
            host,
            "WireGuard peer state not initialized at /tmp/peers.json; add peers with the gateway peer CLI first",
        )
        .to_string();
        assert!(no_peer.contains("WireGuard peer state not initialized"));
        assert!(no_peer.contains("add a peer in Setup"));
        assert!(no_peer.contains("bundled CLI gateway peer add"));
        assert!(!no_peer.contains("gateway host program is not configured"));
    }
}
