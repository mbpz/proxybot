//! Local web UI and JSON API.

use crate::device_registry::DeviceRecord;
use crate::rules::Rules;
use crate::store::{
    HarMetadata, ListFilter, PageCursor, SourceGroups, Store, TlsHost, WsFrameRecord, WsHost,
};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
pub use proxybot_core::SetupInfo;
use proxybot_core::{
    Command, CommandResult, CoreError, CoreErrorKind, DeleteDeviceResponse, EventEnvelope,
    Query as EngineQuery, QueryResponse, RenameDeviceRequest, CA_CERT_CONTENT_DISPOSITION,
    CA_CERT_CONTENT_TYPE, CLEAR_CAPTURES_STATUS, DEFAULT_REQUEST_PAGE_LIMIT,
    DEFAULT_WS_FRAME_LIMIT, RULES_UPDATED_BODY,
};
use serde::Deserialize;
use std::collections::HashMap;
use std::convert::Infallible;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::RwLock;
use tokio_stream::wrappers::{BroadcastStream, ReceiverStream};
use tokio_stream::StreamExt;

const INDEX_HTML: &str = include_str!("../web/index.html");
const CA_PAGE_HTML: &str = include_str!("../web/ca.html");
const TLS_HINTS_JS: &str = include_str!("../web/tls-hints.js");
const CURL_JS: &str = include_str!("../web/curl.js");
const GATEWAY_UI_JS: &str = include_str!("../web/gateway-ui.js");
const BRAND_SVG: &str = include_str!("../../brand/ProxyBot.svg");
/// Bound pending `/api/gateway/status` requests per WebState/Store so a
/// blocked platform provider cannot accumulate unbounded spawn_blocking
/// waiters or HTTP requests on the shared Tokio runtime.
const MAX_PENDING_GATEWAY_STATUS_REQUESTS: usize = 16;

#[derive(Clone)]
pub struct WebState {
    pub store: Arc<Store>,
    pub rules: Arc<RwLock<Rules>>,
    pub rules_path: PathBuf,
    pub ca_pem: Arc<String>,
    pub setup: Arc<SetupInfo>,
}

fn web_core_error(error: CoreError) -> (StatusCode, String) {
    if error.kind() == CoreErrorKind::Internal {
        tracing::error!(%error, "web API error");
    }
    let status = match error.kind() {
        CoreErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
        CoreErrorKind::NotFound => StatusCode::NOT_FOUND,
        CoreErrorKind::Conflict => StatusCode::CONFLICT,
        CoreErrorKind::Unsupported => StatusCode::NOT_IMPLEMENTED,
        CoreErrorKind::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        CoreErrorKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, error.to_string())
}

fn unexpected_response() -> (StatusCode, String) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "unexpected engine response".into(),
    )
}

pub async fn serve(state: WebState, addr: SocketAddr) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/", get(index))
        .route("/brand/ProxyBot.svg", get(brand_svg))
        .route("/curl.js", get(curl_js))
        .route("/gateway-ui.js", get(gateway_ui_js))
        .route("/ca.crt", get(ca_cert))
        .route("/api/setup", get(setup))
        .route("/api/gateway/status", get(gateway_status))
        .route("/api/gateway/doctor", get(gateway_doctor))
        .route("/api/requests", get(list))
        .route("/api/devices", get(sources))
        .route("/api/registry/devices", get(registry_devices))
        .route("/api/registry/devices/{id}", get(registry_device))
        .route("/api/registry/devices/{id}/rename", post(registry_rename))
        .route("/api/registry/devices/{id}/revoke", post(registry_revoke))
        .route("/api/registry/devices/{id}/delete", post(registry_delete))
        .route("/api/requests/{id}", get(detail))
        .route("/api/stream", get(stream))
        .route("/api/ws/hosts", get(ws_hosts))
        .route("/api/ws", get(ws_frames))
        .route("/api/tls/hosts", get(tls_hosts))
        .route("/api/rules", get(get_rules).put(put_rules))
        .route("/tls-hints.js", get(tls_hints_js))
        .route("/api/har", get(har))
        .route("/api/har/summary", get(har_summary))
        .route("/api/clear", post(clear))
        .route("/api/qr.svg", get(qr))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "web UI listening");
    axum::serve(listener, app).await?;
    Ok(())
}

/// Minimal HTTP server reachable from the test device on the LAN. It only
/// serves the CA download page and certificate; the main UI stays on loopback.
pub async fn serve_ca_page(state: WebState, addr: SocketAddr) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/", get(ca_page))
        .route("/brand/ProxyBot.svg", get(brand_svg))
        .route("/ca.crt", get(ca_cert))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "device CA page listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn brand_svg() -> Response {
    (
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        BRAND_SVG,
    )
        .into_response()
}

async fn tls_hints_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        TLS_HINTS_JS,
    )
        .into_response()
}

async fn curl_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        CURL_JS,
    )
        .into_response()
}

async fn gateway_ui_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        GATEWAY_UI_JS,
    )
        .into_response()
}

async fn ca_page(State(state): State<WebState>) -> Html<String> {
    let setup = &state.setup;
    let gateway_section = if setup.gateway_supported {
        format!(
            "<h3>Option B — Wi-Fi-only Gateway (macOS Beta; transparent SingBox/TUN/pf)</h3>\
             <p>Xiaomi/MIUI Android 13 tested path: Wi-Fi details → IP settings → Static, enter an unused same-subnet phone IP, Router/Gateway = <code>{}</code>, DNS = the value previously issued by the router/DHCP, HTTP proxy = Off and VPN = Off (other Android menus may differ); no phone-side root/ADB or router changes are needed. This is the only ordinary Wi-Fi-only gateway path. Requires macOS root/admin for TUN/pf/sing-box supervision and a separately installed, unmodified GPL-3.0 sing-box built with <code>-tags with_gvisor</code> (not bundled or redistributed); operator GPL compliance is the operator's responsibility. ProxyBot does not self-elevate. Check availability with <code>proxybot gateway doctor</code> before starting; after testing switch IP settings back to DHCP/Automatic, restore Wi-Fi to automatic, and confirm networking recovers.</p>",
            setup.lan_ip
        )
    } else {
        String::new()
    };
    let gateway_cleanup = if setup.gateway_supported {
        " If you used Wi-Fi-only Gateway, restore IP settings to DHCP/Automatic and the Wi-Fi Router/Gateway to Automatic, and keep HTTP proxy Off."
    } else {
        ""
    };
    let body = CA_PAGE_HTML
        .replace(
            "{{PROXY}}",
            &format!("{}:{}", setup.lan_ip, setup.proxy_port),
        )
        .replace("{{CA_URL}}", &setup.ca_url)
        .replace("{{GATEWAY_SECTION}}", &gateway_section)
        .replace("{{GATEWAY_CLEANUP}}", gateway_cleanup);
    Html(body)
}

async fn ca_cert(State(state): State<WebState>) -> Response {
    (
        [
            (header::CONTENT_TYPE, CA_CERT_CONTENT_TYPE),
            (header::CONTENT_DISPOSITION, CA_CERT_CONTENT_DISPOSITION),
        ],
        state.ca_pem.as_bytes().to_vec(),
    )
        .into_response()
}

async fn setup(State(state): State<WebState>) -> Result<Json<SetupInfo>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::Setup)
        .map_err(web_core_error)?
    {
        QueryResponse::Setup(info) => Ok(Json(info)),
        _ => Err(unexpected_response()),
    }
}

fn gateway_status_permits(state: &WebState) -> Arc<tokio::sync::Semaphore> {
    static LIMITERS: OnceLock<Mutex<HashMap<usize, Arc<tokio::sync::Semaphore>>>> = OnceLock::new();
    let key = Arc::as_ptr(&state.store) as usize;
    let mut limiters = LIMITERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    limiters
        .entry(key)
        .or_insert_with(|| {
            Arc::new(tokio::sync::Semaphore::new(
                MAX_PENDING_GATEWAY_STATUS_REQUESTS,
            ))
        })
        .clone()
}

/// Never await the synchronous engine status call on a Tokio runtime worker.
/// The provider already runs on its own status thread; `spawn_blocking` keeps
/// the async worker free while the per-WebState semaphore bounds how many
/// pending status requests can pile up behind a blocked provider.
async fn gateway_status(
    State(state): State<WebState>,
) -> Result<Json<proxybot_core::GatewayUiStatus>, (StatusCode, String)> {
    let permit = match gateway_status_permits(&state).try_acquire_owned() {
        Ok(permit) => permit,
        Err(_) => {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                format!(
                    "gateway status busy: at most {MAX_PENDING_GATEWAY_STATUS_REQUESTS} pending requests"
                ),
            ));
        }
    };
    let response = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        state.store.query(EngineQuery::GatewayStatus)
    })
    .await
    .map_err(|error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("gateway status task failed: {error}"),
        )
    })?
    .map_err(web_core_error)?;
    match response {
        QueryResponse::GatewayStatus(status) => Ok(Json(status)),
        _ => Err(unexpected_response()),
    }
}

#[derive(Deserialize)]
struct GatewayDoctorQuery {
    transport: Option<String>,
}

/// Read-only Gateway compatibility doctor exposed by the local Web UI. It
/// delegates to the engine-owned probe so Lite CLI/UI and Desktop share the
/// same status labels; it never starts/stops a backend or exposes secrets.
async fn gateway_doctor(
    State(_state): State<WebState>,
    Query(query): Query<GatewayDoctorQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let transport = match query.transport.as_deref() {
        None | Some("singbox") => "singbox",
        Some("wireguard") => "wireguard",
        Some(other) => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("unknown gateway transport {other:?}; expected singbox or wireguard"),
            ));
        }
    };
    #[cfg(target_os = "macos")]
    {
        use proxybot_engine::gateway::doctor::{compatibility_doctor, CompatibilityDoctorRequest};
        use proxybot_engine::gateway::transport::TransportId;
        let selected = match transport {
            "wireguard" => TransportId::WireGuard,
            _ => TransportId::SingBox,
        };
        let request = CompatibilityDoctorRequest {
            transport: Some(selected),
            ..CompatibilityDoctorRequest::default()
        };
        let report = tokio::task::spawn_blocking(move || compatibility_doctor(&request))
            .await
            .map_err(|error| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("gateway doctor task failed: {error}"),
                )
            })?;
        serde_json::to_value(report).map(Json).map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("serialize gateway doctor report: {error}"),
            )
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = transport;
        Err((
            StatusCode::NOT_IMPLEMENTED,
            "Gateway is supported on macOS only; explicit HTTP proxy mode is available on this platform."
                .into(),
        ))
    }
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(flatten)]
    filter: ListFilter,
    limit: Option<usize>,
    cursor: Option<String>,
}

async fn list(
    State(state): State<WebState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<proxybot_core::RequestPage>, (StatusCode, String)> {
    let cursor = match query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => {
            Some(PageCursor::parse(raw).ok_or_else(|| web_core_error(CoreError::InvalidCursor))?)
        }
        None => None,
    };
    let limit = query.limit.unwrap_or(DEFAULT_REQUEST_PAGE_LIMIT);
    match state
        .store
        .query(EngineQuery::ListRequests {
            filter: query.filter,
            limit,
            cursor,
        })
        .map_err(web_core_error)?
    {
        QueryResponse::Requests(page) => Ok(Json(page)),
        _ => Err(unexpected_response()),
    }
}

async fn sources(
    State(state): State<WebState>,
) -> Result<Json<SourceGroups>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::Sources)
        .map_err(web_core_error)?
    {
        QueryResponse::Sources(groups) => Ok(Json(groups)),
        _ => Err(unexpected_response()),
    }
}

async fn registry_devices(
    State(state): State<WebState>,
) -> Result<Json<Vec<DeviceRecord>>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::ListDevices)
        .map_err(web_core_error)?
    {
        QueryResponse::Devices(devices) => Ok(Json(devices)),
        _ => Err(unexpected_response()),
    }
}

async fn registry_device(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::Device {
            device_id: id.clone(),
        })
        .map_err(web_core_error)?
    {
        QueryResponse::Device(Some(device)) => Ok(Json(device)),
        QueryResponse::Device(None) => {
            Err((StatusCode::NOT_FOUND, format!("device not found: {id}")))
        }
        _ => Err(unexpected_response()),
    }
}

async fn registry_rename(
    State(state): State<WebState>,
    Path(id): Path<String>,
    Json(body): Json<RenameDeviceRequest>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    match state
        .store
        .execute(Command::RenameDevice {
            device_id: id,
            display_name: body.display_name,
            notes: body.notes,
        })
        .map_err(web_core_error)?
    {
        CommandResult::Device(device) => Ok(Json(*device)),
        _ => Err(unexpected_response()),
    }
}

async fn registry_revoke(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    match state
        .store
        .execute(Command::RevokeDevice { device_id: id })
        .map_err(web_core_error)?
    {
        CommandResult::Device(device) => Ok(Json(*device)),
        _ => Err(unexpected_response()),
    }
}

async fn registry_delete(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteDeviceResponse>, (StatusCode, String)> {
    match state
        .store
        .execute(Command::DeleteDevice { device_id: id })
        .map_err(web_core_error)?
    {
        CommandResult::DeviceDeleted(response) => Ok(Json(response)),
        _ => Err(unexpected_response()),
    }
}

async fn detail(
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Response, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::RequestDetail { id })
        .map_err(web_core_error)?
    {
        QueryResponse::Request(Some(detail)) => Ok(Json(detail).into_response()),
        QueryResponse::Request(None) => Err((StatusCode::NOT_FOUND, "request not found".into())),
        _ => Err(unexpected_response()),
    }
}

/// Apply the same core filter contract as `/api/requests` to a live SSE
/// envelope. WebSocket notifications are not request rows and always pass.
#[allow(dead_code)]
fn filter_stream_event(filter: &ListFilter, raw: &str) -> Option<String> {
    match serde_json::from_str::<EventEnvelope>(raw) {
        Ok(envelope) if envelope.passes_filter(filter) => Some(raw.to_string()),
        _ => None,
    }
}

async fn stream(
    State(state): State<WebState>,
    Query(filter): Query<ListFilter>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let receiver = state.store.subscribe();
    let stream = BroadcastStream::new(receiver).filter_map(move |item| {
        let envelope = item.ok()?;
        if !envelope.passes_filter(&filter) {
            return None;
        }
        let data = serde_json::to_string(&envelope).ok()?;
        Some(Ok(Event::default().event("request").data(data)))
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn get_rules(State(state): State<WebState>) -> Response {
    let rules = state.rules.read().await;
    (
        [(header::CONTENT_TYPE, "text/yaml; charset=utf-8")],
        rules.to_yaml(),
    )
        .into_response()
}

async fn put_rules(
    State(state): State<WebState>,
    body: String,
) -> Result<Response, (StatusCode, String)> {
    let parsed = Rules::parse(&body).map_err(web_core_error)?;
    Rules::save(&state.rules_path, &body).map_err(web_core_error)?;
    *state.rules.write().await = parsed;
    Ok((StatusCode::OK, RULES_UPDATED_BODY).into_response())
}

#[derive(Deserialize)]
struct HarQuery {
    #[serde(flatten)]
    filter: ListFilter,
    limit: Option<usize>,
}

fn validate_har_query(query: &HarQuery) -> Result<Option<usize>, (StatusCode, String)> {
    if query.limit == Some(0) {
        return Err(web_core_error(CoreError::InvalidLimit {
            message: "limit must be positive".into(),
        }));
    }
    Ok(query.limit)
}

const HAR_STREAM_CHUNK_BYTES: usize = 16 * 1024;

/// Bridges the blocking SQLite/JSON writer into a bounded async channel so
/// large HAR exports stream to the client with a small memory footprint.
struct HarChannelWriter {
    tx: Option<tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>>,
    buffer: Vec<u8>,
}

impl HarChannelWriter {
    fn new(tx: tokio::sync::mpsc::Sender<Result<Bytes, io::Error>>) -> Self {
        Self {
            tx: Some(tx),
            buffer: Vec::with_capacity(HAR_STREAM_CHUNK_BYTES),
        }
    }

    fn flush_buffer(&mut self) -> io::Result<()> {
        if self.buffer.is_empty() {
            return Ok(());
        }
        let chunk = std::mem::take(&mut self.buffer);
        let Some(tx) = self.tx.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "HAR stream already finished",
            ));
        };
        tx.blocking_send(Ok(Bytes::from(chunk)))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "HAR client disconnected"))
    }

    fn finish(mut self) -> io::Result<()> {
        let result = self.flush_buffer();
        self.tx.take();
        result
    }

    fn send_error(mut self, error: CoreError) {
        if self.flush_buffer().is_ok() {
            if let Some(tx) = self.tx.take() {
                let _ = tx.blocking_send(Err(io::Error::other(error.to_string())));
            }
        }
    }
}

impl Write for HarChannelWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        if self.buffer.len() >= HAR_STREAM_CHUNK_BYTES {
            self.flush_buffer()?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_buffer()
    }
}

async fn har(
    State(state): State<WebState>,
    Query(query): Query<HarQuery>,
) -> Result<Response, (StatusCode, String)> {
    let limit = validate_har_query(&query)?;
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, io::Error>>(4);
    let store = state.store.clone();
    let filter = query.filter;
    tokio::task::spawn_blocking(move || {
        let mut writer = HarChannelWriter::new(tx);
        match store.write_har(&filter, limit, &mut writer) {
            Ok(_) => {
                let _ = writer.finish();
            }
            Err(error) => writer.send_error(error),
        }
    });
    let body = Body::from_stream(ReceiverStream::new(rx));
    Ok((
        [
            (header::CONTENT_TYPE, "application/json"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"proxybot.har\"",
            ),
        ],
        body,
    )
        .into_response())
}

async fn har_summary(
    State(state): State<WebState>,
    Query(query): Query<HarQuery>,
) -> Result<Json<HarMetadata>, (StatusCode, String)> {
    let limit = validate_har_query(&query)?;
    state
        .store
        .har_summary(&query.filter, limit)
        .map(Json)
        .map_err(web_core_error)
}

async fn clear(State(state): State<WebState>) -> Result<StatusCode, (StatusCode, String)> {
    match state
        .store
        .execute(Command::ClearCaptures)
        .map_err(web_core_error)?
    {
        CommandResult::CapturesCleared => {
            Ok(StatusCode::from_u16(CLEAR_CAPTURES_STATUS).unwrap_or(StatusCode::NO_CONTENT))
        }
        _ => Err(unexpected_response()),
    }
}

#[derive(Deserialize)]
struct WsQuery {
    host: Option<String>,
    limit: Option<usize>,
}

async fn tls_hosts(
    State(state): State<WebState>,
) -> Result<Json<Vec<TlsHost>>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::TlsHosts)
        .map_err(web_core_error)?
    {
        QueryResponse::TlsHosts(hosts) => Ok(Json(hosts)),
        _ => Err(unexpected_response()),
    }
}

async fn ws_hosts(
    State(state): State<WebState>,
) -> Result<Json<Vec<WsHost>>, (StatusCode, String)> {
    match state
        .store
        .query(EngineQuery::WsHosts)
        .map_err(web_core_error)?
    {
        QueryResponse::WsHosts(hosts) => Ok(Json(hosts)),
        _ => Err(unexpected_response()),
    }
}

async fn ws_frames(
    State(state): State<WebState>,
    Query(query): Query<WsQuery>,
) -> Result<Json<Vec<WsFrameRecord>>, (StatusCode, String)> {
    let host = query.host.unwrap_or_default();
    if host.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let limit = query.limit.unwrap_or(DEFAULT_WS_FRAME_LIMIT);
    match state
        .store
        .query(EngineQuery::WsFrames { host, limit })
        .map_err(web_core_error)?
    {
        QueryResponse::WsFrames(frames) => Ok(Json(frames)),
        _ => Err(unexpected_response()),
    }
}

#[derive(Deserialize)]
struct QrQuery {
    data: Option<String>,
}

async fn qr(
    State(state): State<WebState>,
    Query(query): Query<QrQuery>,
) -> Result<Response, (StatusCode, String)> {
    let data = query
        .data
        .unwrap_or_else(|| state.setup.ca_page_url.clone());
    let code = qrcode::QrCode::new(data.as_bytes())
        .map_err(|error| (StatusCode::BAD_REQUEST, format!("qr error: {error}")))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .dark_color(qrcode::render::svg::Color("#e6edf3"))
        .light_color(qrcode::render::svg::Color("#0d1117"))
        .build();
    Ok((
        [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
        svg,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::RequestSummary;

    fn summary(host: &str, app: Option<&str>) -> RequestSummary {
        RequestSummary {
            id: 7,
            ts: 1_000,
            client_ip: Some("192.168.3.190".into()),
            source_type: "gateway".into(),
            peer_ip: Some("127.0.0.1".into()),
            device_id: None,
            connection_id: Some("conn-1".into()),
            identity_source: "tun_source_ip".into(),
            confidence: "inferred".into(),
            scheme: "https".into(),
            method: "GET".into(),
            host: host.into(),
            path: "/api/users".into(),
            status: Some(200),
            duration_ms: Some(12),
            app: app.map(str::to_string),
            app_source: app.map(|_| "rule".to_string()),
            content_type: Some("application/json".into()),
            resp_size: Some(42),
        }
    }

    fn event(row: &RequestSummary) -> String {
        serde_json::json!({
            "type": "request",
            "request": row,
        })
        .to_string()
    }

    #[test]
    fn setup_info_reports_the_runtime_passthrough_path() {
        let info = SetupInfo {
            platform: "windows".into(),
            data_dir: r"D:\custom-data\ProxyBot".into(),
            passthrough_path: r"D:\custom-data\ProxyBot\rules\passthrough.txt".into(),
            gateway_supported: false,
            lan_ip: "192.168.1.10".into(),
            quic_policy: "direct".into(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 8899,
            ca_port: 8090,
            ca_url: "http://192.168.1.10:8090/ca.crt".into(),
            ca_page_url: "http://192.168.1.10:8090/".into(),
            gateway_active: false,
        };
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["platform"], "windows");
        assert_eq!(
            json["passthrough_path"],
            r"D:\custom-data\ProxyBot\rules\passthrough.txt"
        );
        assert!(json["passthrough_path"]
            .as_str()
            .unwrap()
            .contains("ProxyBot"));
        assert!(!json["passthrough_path"]
            .as_str()
            .unwrap()
            .contains("Library/Application Support"));
    }

    #[test]
    fn live_stream_uses_the_same_filter_contract_as_list() {
        let row = summary("example.com", Some("WeChat"));
        let raw = event(&row);

        let matching = [
            ListFilter {
                q: Some("users".into()),
                ..Default::default()
            },
            ListFilter {
                app: Some("WeChat".into()),
                ..Default::default()
            },
            ListFilter {
                method: Some("get".into()),
                ..Default::default()
            },
            ListFilter {
                status: Some("2".into()),
                ..Default::default()
            },
            ListFilter {
                client_ip: Some("192.168.3.190".into()),
                ..Default::default()
            },
            ListFilter {
                source_type: Some("gateway".into()),
                ..Default::default()
            },
            ListFilter {
                host: Some("example.com".into()),
                ..Default::default()
            },
        ];
        for filter in matching {
            assert_eq!(
                filter_stream_event(&filter, &raw),
                Some(raw.clone()),
                "expected match for {filter:?}"
            );
        }

        let non_matching = [
            ListFilter {
                q: Some("other.example".into()),
                ..Default::default()
            },
            ListFilter {
                app: Some("Douyin".into()),
                ..Default::default()
            },
            ListFilter {
                method: Some("POST".into()),
                ..Default::default()
            },
            ListFilter {
                status: Some("4".into()),
                ..Default::default()
            },
            ListFilter {
                client_ip: Some("192.168.3.191".into()),
                ..Default::default()
            },
            ListFilter {
                source_type: Some("local_proxy".into()),
                ..Default::default()
            },
            ListFilter {
                host: Some("sub.example.com".into()),
                ..Default::default()
            },
            ListFilter {
                unknown: Some(true),
                ..Default::default()
            },
        ];
        for filter in non_matching {
            assert_eq!(
                filter_stream_event(&filter, &raw),
                None,
                "expected rejection for {filter:?}"
            );
        }

        let ws = r#"{"type":"ws","host":"example.com"}"#;
        let strict = ListFilter {
            app: Some("Douyin".into()),
            ..Default::default()
        };
        assert_eq!(filter_stream_event(&strict, ws), Some(ws.to_string()));
    }

    fn temp_web_dir(name: &str) -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "proxybot-web-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn test_web_state(dir: &std::path::Path) -> WebState {
        let rules_path = dir.join("rules").join("apps.yaml");
        let setup_value = SetupInfo {
            platform: "macos".into(),
            data_dir: dir.display().to_string(),
            passthrough_path: dir
                .join("rules")
                .join("passthrough.txt")
                .display()
                .to_string(),
            gateway_supported: cfg!(target_os = "macos"),
            lan_ip: "192.0.2.1".into(),
            quic_policy: "direct".into(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 8899,
            ca_port: 8090,
            ca_url: "http://192.0.2.1:8090/ca.crt".into(),
            ca_page_url: "http://192.0.2.1:8090/".into(),
            gateway_active: false,
        };
        let setup = Arc::new(setup_value.clone());
        let status_dir = dir.to_path_buf();
        let config = proxybot_engine::EngineConfig::new(env!("CARGO_PKG_VERSION"))
            .with_setup(setup_value)
            .with_gateway_status(Arc::new(move || {
                crate::gateway_ui::current_status(&status_dir)
            }))
            .with_event_capacity(32);
        let store = Arc::new(Store::open_with_config(&dir.join("history.sqlite"), config).unwrap());
        WebState {
            store,
            rules: Arc::new(RwLock::new(Rules::default())),
            rules_path,
            ca_pem: Arc::new(String::new()),
            setup,
        }
    }

    #[tokio::test]
    async fn gateway_status_handler_returns_ui_contract() {
        let dir = temp_web_dir("gateway-status");
        let state = test_web_state(&dir);
        let Json(status) = gateway_status(State(state.clone())).await.unwrap();
        assert_eq!(status.supported, cfg!(target_os = "macos"));
        assert_eq!(
            status.peer_online_window_ms,
            crate::gateway_ui::PEER_ONLINE_WINDOW_MS
        );
        if status.supported {
            assert!(matches!(
                status.source.as_str(),
                "none" | "wireguard_daemon" | "singbox_supervisor"
            ));
            if !status.available {
                assert_eq!(status.transport, None);
                assert!(status.traffic.is_none());
            }
        } else {
            assert_eq!(status.source, "unsupported");
            assert!(!status.available);
            assert_eq!(status.transport, None);
        }
        let json = serde_json::to_value(&status).unwrap();
        assert!(json.get("traffic").is_some());
        assert!(json.get("timeline").is_some());
        assert!(json.get("requested_policy").is_some());
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn registry_api_lists_renames_revokes_and_deletes_devices() {
        use crate::device_registry::{DeviceResolution, DeviceStatus, DeviceTransport};
        use crate::gateway_handoff::{HandoffPeer, HandoffSigner};

        let dir = temp_web_dir("registry-api");
        let state = test_web_state(&dir);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let signer =
            HandoffSigner::generate_instance_lifetime("web-api-test", 1, "test-net").unwrap();
        let wg_verified = signer
            .issue_verified(
                HandoffPeer::wireguard_peer(
                    "web-api-wireguard-key",
                    "10.7.0.2".parse().unwrap(),
                    Some("Phone".into()),
                ),
                now,
            )
            .unwrap();
        let wg = match state.store.observe_verified(&wg_verified, now).unwrap() {
            DeviceResolution::Active(record) => record,
            other => panic!("expected active WireGuard record, got {other:?}"),
        };
        let tun_verified = signer
            .issue_verified(
                HandoffPeer::tun_source_ip("192.0.2.10".parse().unwrap(), Some("Tablet".into())),
                now,
            )
            .unwrap();
        let tun = match state.store.observe_verified(&tun_verified, now).unwrap() {
            DeviceResolution::Active(record) => record,
            other => panic!("expected active TUN record, got {other:?}"),
        };

        let Json(list) = registry_devices(State(state.clone())).await.unwrap();
        assert_eq!(list.len(), 2);
        let listed_wg = list.iter().find(|d| d.device_id == wg.device_id).unwrap();
        assert_eq!(listed_wg.transport, DeviceTransport::WireGuard);
        assert_eq!(listed_wg.confidence, "confirmed");
        assert_eq!(
            listed_wg.public_key.as_deref(),
            Some("web-api-wireguard-key")
        );
        let listed_tun = list.iter().find(|d| d.device_id == tun.device_id).unwrap();
        assert_eq!(listed_tun.transport, DeviceTransport::SingBox);
        assert_eq!(listed_tun.confidence, "inferred");
        assert_eq!(listed_tun.source_ip, Some("192.0.2.10".parse().unwrap()));

        let Json(renamed) = registry_rename(
            State(state.clone()),
            Path(wg.device_id.clone()),
            Json(RenameDeviceRequest {
                display_name: "Phone Lab".into(),
                notes: Some("web API note".into()),
            }),
        )
        .await
        .unwrap();
        assert_eq!(renamed.display_name, "Phone Lab");
        assert_eq!(renamed.notes, "web API note");

        let conflict = registry_rename(
            State(state.clone()),
            Path(wg.device_id.clone()),
            Json(RenameDeviceRequest {
                display_name: "Tablet".into(),
                notes: None,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(conflict.0, StatusCode::CONFLICT);

        let Json(revoked) = registry_revoke(State(state.clone()), Path(wg.device_id.clone()))
            .await
            .unwrap();
        assert_eq!(revoked.status, DeviceStatus::Revoked);
        assert!(revoked.revoked_at_ms.is_some());

        let Json(deleted) = registry_delete(State(state.clone()), Path(wg.device_id.clone()))
            .await
            .unwrap();
        assert!(deleted.deleted);
        assert_eq!(deleted.device_id, wg.device_id);
        let missing = registry_delete(State(state.clone()), Path(wg.device_id.clone()))
            .await
            .unwrap_err();
        assert_eq!(missing.0, StatusCode::NOT_FOUND);
        let Json(remaining) = registry_devices(State(state.clone())).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].device_id, tun.device_id);

        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    type BlockingGate = Arc<(Mutex<bool>, std::sync::Condvar)>;

    fn test_captured() -> crate::store::Captured {
        crate::store::Captured {
            ts_ms: 1_000,
            client_ip: Some("127.0.0.1".into()),
            source_type: "local_proxy".into(),
            peer_ip: Some("127.0.0.1".into()),
            device_id: None,
            connection_id: Some("conn".into()),
            identity_source: "unknown".into(),
            confidence: "unknown".into(),
            scheme: "http".into(),
            method: "GET".into(),
            host: "web-status-runtime.test".into(),
            path: "/captured-during-status-wait".into(),
            status: Some(200),
            duration_ms: Some(1),
            app: None,
            app_source: None,
            req_headers: Vec::new(),
            req_body: None,
            req_truncated: false,
            req_body_state: "none".into(),
            resp_headers: Vec::new(),
            resp_body: None,
            resp_truncated: false,
            content_type: None,
            error: None,
        }
    }

    fn blocking_web_state(
        dir: &std::path::Path,
        gateway_status_waiters: usize,
    ) -> (WebState, Arc<std::sync::atomic::AtomicBool>, BlockingGate) {
        let rules_path = dir.join("rules").join("apps.yaml");
        let setup_value = SetupInfo {
            platform: "macos".into(),
            data_dir: dir.display().to_string(),
            passthrough_path: dir
                .join("rules")
                .join("passthrough.txt")
                .display()
                .to_string(),
            gateway_supported: cfg!(target_os = "macos"),
            lan_ip: "192.0.2.1".into(),
            quic_policy: "direct".into(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 8899,
            ca_port: 8090,
            ca_url: "http://192.0.2.1:8090/ca.crt".into(),
            ca_page_url: "http://192.0.2.1:8090/".into(),
            gateway_active: false,
        };
        let setup = Arc::new(setup_value.clone());
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let release_gate: BlockingGate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let provider_entered = entered.clone();
        let provider_gate = release_gate.clone();
        let config = proxybot_engine::EngineConfig::new(env!("CARGO_PKG_VERSION"))
            .with_setup(setup_value)
            .with_gateway_status(Arc::new(move || {
                provider_entered.store(true, std::sync::atomic::Ordering::SeqCst);
                let (lock, condvar) = &*provider_gate;
                let mut released = lock.lock().unwrap_or_else(|p| p.into_inner());
                while !*released {
                    released = condvar.wait(released).unwrap_or_else(|p| p.into_inner());
                }
                proxybot_core::empty_gateway_status(true, "none", "stopped", None)
            }))
            .with_gateway_status_waiters(gateway_status_waiters)
            .with_event_capacity(32);
        let store = Arc::new(Store::open_with_config(&dir.join("history.sqlite"), config).unwrap());
        (
            WebState {
                store,
                rules: Arc::new(RwLock::new(Rules::default())),
                rules_path,
                ca_pem: Arc::new(String::new()),
                setup,
            },
            entered,
            release_gate,
        )
    }

    fn release_gate(gate: &BlockingGate) {
        let (lock, condvar) = &**gate;
        *lock.lock().unwrap_or_else(|p| p.into_inner()) = true;
        condvar.notify_all();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn gateway_status_waits_do_not_block_tokio_runtime_workers() {
        use std::time::Duration;

        let dir = temp_web_dir("gateway-status-runtime");
        let (state, entered, gate) = blocking_web_state(&dir, 8);
        let status_state_a = state.clone();
        let status_state_b = state.clone();
        let status_a = tokio::spawn(async move { gateway_status(State(status_state_a)).await });
        let status_b = tokio::spawn(async move { gateway_status(State(status_state_b)).await });
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let metrics = state.store.metrics();
                if entered.load(std::sync::atomic::Ordering::SeqCst)
                    && metrics.gateway_status_waiters == 2
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("two status handlers must be waiting on the off-worker status boundary");
        assert!(!status_a.is_finished() && !status_b.is_finished());

        // Ordinary query/capture work on the same 2-worker Tokio runtime must
        // still be schedulable while both status requests wait out the provider.
        let progress_state = state.clone();
        let progress = tokio::spawn(async move {
            let sources = progress_state.store.query(EngineQuery::Sources)?;
            let summary = progress_state.store.record_request(&test_captured())?;
            Ok::<_, CoreError>((matches!(sources, QueryResponse::Sources(_)), summary.id))
        });
        let (sources_ok, captured_id) = tokio::time::timeout(Duration::from_millis(500), progress)
            .await
            .expect("ordinary query/capture must progress while status waits")
            .unwrap()
            .unwrap();
        assert!(sources_ok);
        assert_eq!(captured_id, 1);

        state.store.cancel().unwrap();
        for (label, status) in [("a", status_a), ("b", status_b)] {
            let error = tokio::time::timeout(Duration::from_secs(1), status)
                .await
                .unwrap_or_else(|_| panic!("status request {label} did not exit after cancel"))
                .unwrap()
                .unwrap_err();
            assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
            assert!(
                error.1.contains("cancelled"),
                "unexpected cancel error for {label}: {}",
                error.1
            );
        }
        assert_eq!(state.store.metrics().gateway_status_waiters, 0);
        release_gate(&gate);
        state.store.join().unwrap();
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn gateway_status_pending_requests_are_bounded_and_shutdown_releases_waiters() {
        use std::time::Duration;

        let dir = temp_web_dir("gateway-status-bounded");
        let (state, entered, gate) = blocking_web_state(&dir, 4);
        let total = MAX_PENDING_GATEWAY_STATUS_REQUESTS + 8;
        let mut requests = Vec::new();
        for _ in 0..total {
            let request_state = state.clone();
            requests.push(tokio::spawn(async move {
                gateway_status(State(request_state)).await
            }));
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let metrics = state.store.metrics();
                let finished = requests.iter().filter(|task| task.is_finished()).count();
                if entered.load(std::sync::atomic::Ordering::SeqCst)
                    && metrics.gateway_status_waiters == 4
                    && metrics.gateway_status_rejected_busy_total >= 1
                    && finished >= total - 4
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("pending status requests must be bounded and excess rejected");
        let bounded = state.store.metrics();
        assert_eq!(bounded.gateway_status_waiters, 4);
        assert!(bounded.gateway_status_rejected_busy_total >= 1);

        // Close the engine while the provider is still blocked: all waiting
        // spawn_blocking tasks and HTTP requests must finish without leaking
        // waiters or permits.
        state.store.shutdown().unwrap();
        for request in requests {
            let result = tokio::time::timeout(Duration::from_secs(1), request)
                .await
                .expect("status request exits after close")
                .unwrap();
            let error =
                result.expect_err("blocked provider request must not return Ok after close");
            assert_eq!(error.0, StatusCode::SERVICE_UNAVAILABLE);
        }
        assert_eq!(state.store.metrics().gateway_status_waiters, 0);
        release_gate(&gate);
        state.store.join().unwrap();
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod core_parity_tests {
    //! PB2-D1a-R (MIN-46): web-handler level parity for WS limits and the
    //! exact error strings returned by the existing Lite handlers.

    use super::*;
    use crate::store::WsFrameInput;
    use proxybot_core as core;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use tokio::sync::RwLock;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn test_state(label: &str) -> (WebState, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-web-core-parity-{label}-{}-{}.sqlite",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp web state dir");
        std::fs::create_dir_all(dir.join("rules")).expect("create temp rules dir");
        let setup_value = SetupInfo {
            platform: "macos".into(),
            data_dir: dir.display().to_string(),
            passthrough_path: dir
                .join("rules")
                .join("passthrough.txt")
                .display()
                .to_string(),
            gateway_supported: cfg!(target_os = "macos"),
            lan_ip: "192.0.2.1".into(),
            quic_policy: "direct".into(),
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 8899,
            ca_port: 8090,
            ca_url: "http://192.0.2.1:8090/ca.crt".into(),
            ca_page_url: "http://192.0.2.1:8090/".into(),
            gateway_active: false,
        };
        let setup = Arc::new(setup_value.clone());
        let status_dir = dir.clone();
        let config = proxybot_engine::EngineConfig::new(env!("CARGO_PKG_VERSION"))
            .with_setup(setup_value)
            .with_gateway_status(Arc::new(move || {
                crate::gateway_ui::current_status(&status_dir)
            }))
            .with_event_capacity(32);
        let store = Arc::new(
            Store::open_with_config(&dir.join("history.sqlite"), config).expect("open store"),
        );
        (
            WebState {
                store,
                rules: Arc::new(RwLock::new(Rules::default())),
                rules_path: dir.join("rules").join("apps.yaml"),
                ca_pem: Arc::new(String::new()),
                setup,
            },
            dir,
        )
    }

    #[tokio::test]
    async fn ws_frames_limit_and_empty_host_contract_match_core() {
        let (state, dir) = test_state("ws-limit");
        for i in 0..2005_i64 {
            state
                .store
                .insert_ws_frame(&WsFrameInput {
                    ts_ms: 1_000 + i,
                    host: "example.com".into(),
                    client_ip: Some("192.168.3.190".into()),
                    direction: "c2s".into(),
                    opcode: 1,
                    size: 1,
                    encoding: "utf8".into(),
                    payload: "x".into(),
                    truncated: false,
                })
                .expect("insert ws frame");
        }
        for limit in [None, Some(0), Some(1), Some(2), Some(500), Some(9999)] {
            let Json(rows) = ws_frames(
                State(state.clone()),
                Query(WsQuery {
                    host: Some("example.com".into()),
                    limit,
                }),
            )
            .await
            .expect("ws_frames must not fail");
            let expected = core::ws_frame_limit(limit).min(2005);
            assert_eq!(
                rows.len(),
                expected,
                "WS limit {limit:?} must match core::ws_frame_limit"
            );
        }
        assert_eq!(core::ws_frame_limit(None), 500);
        assert_eq!(core::ws_frame_limit(Some(9999)), 2000);

        // Empty / absent host returns an empty array regardless of limit.
        for host in [Some(String::new()), None] {
            let Json(rows) = ws_frames(
                State(state.clone()),
                Query(WsQuery {
                    host,
                    limit: Some(10),
                }),
            )
            .await
            .expect("empty host must not fail");
            assert!(rows.is_empty());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn error_wire_wording_matches_core_error_contract() {
        let (state, dir) = test_state("errors");

        // GET /api/requests/{id}: 404 "request not found" (no id suffix).
        let Err((status, message)) = detail(State(state.clone()), Path(999)).await else {
            panic!("missing request must fail");
        };
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(message, "request not found");
        assert_eq!(
            message,
            core::CoreError::RequestNotFound { id: 999 }.to_string(),
            "request-not-found wire wording drifted"
        );

        // HAR summary limit=0: 400 "limit must be positive".
        let Err((status, message)) = har_summary(
            State(state.clone()),
            Query(HarQuery {
                filter: ListFilter::default(),
                limit: Some(0),
            }),
        )
        .await
        else {
            panic!("limit 0 must fail");
        };
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(message, "limit must be positive");
        assert_eq!(
            message,
            core::CoreError::InvalidLimit {
                message: message.clone()
            }
            .to_string()
        );

        // Missing registry device: 404 "device not found: {id}".
        let Err((status, message)) =
            registry_device(State(state.clone()), Path("missing-device".to_string())).await
        else {
            panic!("missing device must fail");
        };
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(
            message,
            core::CoreError::DeviceNotFound {
                device_id: "missing-device".into()
            }
            .to_string()
        );

        // CoreError status classing matches CoreErrorKind (stable adapter map).
        let conflict_error = core::CoreError::DisplayNameConflict {
            display_name: "Phone".into(),
        };
        let (status, message) = web_core_error(conflict_error.clone());
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(message, conflict_error.to_string());
        assert_eq!(conflict_error.kind(), core::CoreErrorKind::Conflict);
        let (status, _) = web_core_error(core::CoreError::DeviceNotFound {
            device_id: "dev_x".into(),
        });
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = web_core_error(core::CoreError::InvalidDisplayName {
            message: "display name must be 1..=64 non-control characters".into(),
        });
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // PUT /api/rules invalid YAML: 400 "invalid rules: <detail>".
        let Err((status, message)) =
            put_rules(State(state.clone()), "{invalid: [".to_string()).await
        else {
            panic!("invalid rules YAML must fail");
        };
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let detail_text = message
            .strip_prefix("invalid rules: ")
            .expect("invalid-rules marker prefix");
        assert_eq!(
            message,
            core::CoreError::InvalidRules {
                message: detail_text.to_string()
            }
            .to_string()
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn request_list_default_clamped_limits_and_cursor_contract_match_core() {
        let (state, dir) = test_state("list-limits");
        for i in 0..1005_i64 {
            state
                .store
                .insert(&crate::store::Captured {
                    ts_ms: 1_000 + i,
                    client_ip: Some("127.0.0.1".into()),
                    source_type: "local_proxy".into(),
                    peer_ip: Some("127.0.0.1".into()),
                    device_id: None,
                    connection_id: Some("conn".into()),
                    identity_source: "unknown".into(),
                    confidence: "unknown".into(),
                    scheme: "http".into(),
                    method: "GET".into(),
                    host: "127.0.0.1".into(),
                    path: "/".into(),
                    status: Some(200),
                    duration_ms: Some(1),
                    app: None,
                    app_source: None,
                    req_headers: Vec::new(),
                    req_body: None,
                    req_truncated: false,
                    req_body_state: "none".into(),
                    resp_headers: Vec::new(),
                    resp_body: None,
                    resp_truncated: false,
                    content_type: None,
                    error: None,
                })
                .expect("insert request");
        }
        let Json(page) = list(
            State(state.clone()),
            Query(ListQuery {
                filter: ListFilter::default(),
                limit: None,
                cursor: None,
            }),
        )
        .await
        .expect("default list page");
        assert_eq!(page.total, 1005);
        assert_eq!(page.items.len(), core::DEFAULT_REQUEST_PAGE_LIMIT);
        assert!(page.next_cursor.is_some());

        let Json(page) = list(
            State(state.clone()),
            Query(ListQuery {
                filter: ListFilter::default(),
                limit: Some(core::MAX_REQUEST_PAGE_LIMIT + 1),
                cursor: None,
            }),
        )
        .await
        .expect("over-limit list page");
        assert_eq!(page.items.len(), core::MAX_REQUEST_PAGE_LIMIT);

        let Json(page) = list(
            State(state.clone()),
            Query(ListQuery {
                filter: ListFilter::default(),
                limit: Some(0),
                cursor: None,
            }),
        )
        .await
        .expect("zero limit clamps to one");
        assert_eq!(page.items.len(), 1);

        // Whitespace-only cursor behaves as absent (first page).
        let Json(page) = list(
            State(state.clone()),
            Query(ListQuery {
                filter: ListFilter::default(),
                limit: Some(1),
                cursor: Some("   ".into()),
            }),
        )
        .await
        .expect("blank cursor is first page");
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.total, 1005);

        let Err((status, message)) = list(
            State(state.clone()),
            Query(ListQuery {
                filter: ListFilter::default(),
                limit: Some(10),
                cursor: Some("not-a-cursor".into()),
            }),
        )
        .await
        else {
            panic!("invalid cursor must be rejected");
        };
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(message, "invalid cursor");
        assert_eq!(message, core::CoreError::InvalidCursor.to_string());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn clear_status_ca_headers_and_rules_response_match_core_constants() {
        let (state, dir) = test_state("misc-constants");

        let status = clear(State(state.clone())).await.expect("clear succeeds");
        assert_eq!(status.as_u16(), core::CLEAR_CAPTURES_STATUS);
        assert_eq!(status, StatusCode::NO_CONTENT);

        let response = ca_cert(State(state.clone())).await;
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            core::CA_CERT_CONTENT_TYPE
        );
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .unwrap()
                .to_str()
                .unwrap(),
            core::CA_CERT_CONTENT_DISPOSITION
        );

        let response = put_rules(State(state.clone()), "apps: []\n".to_string())
            .await
            .expect("valid rules YAML is accepted");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .expect("read rules response body");
        assert_eq!(&bytes[..], core::RULES_UPDATED_BODY.as_bytes());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn shared_brand_mark_is_served_to_main_and_public_ca_pages() {
        let response = brand_svg().await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            "image/svg+xml; charset=utf-8"
        );
        let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .expect("read brand response body");
        assert_eq!(&bytes[..], BRAND_SVG.as_bytes());

        let Html(index_body) = index().await;
        let (ca_state, dir) = test_state("brand-pages");
        let Html(ca_body) = ca_page(State(ca_state)).await;
        for body in [index_body, ca_body.as_str()] {
            assert!(body.contains("rel=\"icon\""));
            assert!(body.contains("href=\"/brand/ProxyBot.svg\""));
            assert!(body.contains("src=\"/brand/ProxyBot.svg\""));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn ca_page_is_public_wifi_only_onboarding_without_wireguard() {
        let (state, dir) = test_state("ca-page");
        let Html(body) = ca_page(State(state.clone())).await;
        assert!(!body.contains("{{PROXY}}"));
        assert!(!body.contains("{{CA_URL}}"));
        assert!(!body.contains("{{GATEWAY_SECTION}}"));
        assert!(!body.contains("{{GATEWAY_CLEANUP}}"));
        assert!(body.contains("http://192.0.2.1:8090/ca.crt"));
        assert!(body.contains("192.0.2.1:8088"));
        assert!(body.contains("Download CA certificate"));
        assert!(body.contains("Scan the public CA QR code"));
        assert!(body.contains("install manually"));
        assert!(body.contains("iOS") && body.contains("Android"));
        assert!(body.contains("Trusted credentials") && body.contains("user CA"));
        assert!(body.contains("More security settings"));
        assert!(body.contains("MIUI stale-proxy cache"));
        assert!(body.contains("reboot the phone"));
        assert!(body.contains("Wi-Fi") && body.contains("HTTP proxy"));
        assert!(body.contains("Router/Gateway"));
        assert!(body.contains("ca.key"));
        assert!(!body.to_ascii_lowercase().contains("begin certificate"));
        assert!(!body.to_ascii_lowercase().contains("private key\n"));
        assert!(!body.contains("WireGuard"));
        assert!(!body.contains("VPN tunnel"));
        assert!(!body.contains("VPN client"));
        if cfg!(target_os = "macos") {
            assert!(body.contains("Wi-Fi-only Gateway"));
            assert!(body.contains("SingBox/TUN/pf"));
            assert!(body.contains("root"));
            assert!(body.contains("GPL-3.0"));
            assert!(body.contains("not bundled"));
            assert!(body.contains("proxybot gateway doctor"));
            assert!(body.contains("IP settings → Static"));
            assert!(body.contains("same-subnet phone IP"));
            assert!(body.contains("DNS = the value previously issued by the router/DHCP"));
            assert!(body.contains("HTTP proxy = Off and VPN = Off"));
            assert!(body.contains("no phone-side root/ADB or router changes"));
            assert!(body.contains("switch IP settings back to DHCP/Automatic"));
            assert!(body.contains("restore IP settings to DHCP/Automatic"));
        } else {
            assert!(!body.contains("Wi-Fi-only Gateway"));
        }
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gateway_doctor_endpoint_is_typed_read_only_and_rejects_bad_transport() {
        let (state, dir) = test_state("doctor-api");
        let bad = gateway_doctor(
            State(state.clone()),
            Query(GatewayDoctorQuery {
                transport: Some("bogus".into()),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(bad.0, StatusCode::BAD_REQUEST);
        #[cfg(target_os = "macos")]
        {
            let Json(report) = gateway_doctor(
                State(state.clone()),
                Query(GatewayDoctorQuery {
                    transport: Some("singbox".into()),
                }),
            )
            .await
            .unwrap();
            assert_eq!(report["schema_version"], 1);
            assert_eq!(report["effective_transport"], "singbox");
            assert!(report["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["id"] == "privileges"));
            assert!(report["overall"].is_string());
            assert!(!report.to_string().contains("PRIVATE KEY"));
            let Json(wireguard) = gateway_doctor(
                State(state.clone()),
                Query(GatewayDoctorQuery {
                    transport: Some("wireguard".into()),
                }),
            )
            .await
            .unwrap();
            assert_eq!(wireguard["effective_transport"], "wireguard");
            assert!(wireguard["checks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|check| check["id"] == "wireguard_prerequisites"));
        }
        #[cfg(not(target_os = "macos"))]
        {
            let (status, _) = gateway_doctor(
                State(state.clone()),
                Query(GatewayDoctorQuery {
                    transport: Some("singbox".into()),
                }),
            )
            .await
            .unwrap_err();
            assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
        }
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
