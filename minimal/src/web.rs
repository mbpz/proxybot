//! Local web UI and JSON API.

use crate::device_registry::DeviceRecord;
use crate::rules::Rules;
use crate::store::{
    HarMetadata, ListFilter, PageCursor, RequestPage, RequestSummary, Store, TlsHost,
    WsFrameRecord, WsHost,
};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};
use tokio_stream::wrappers::{BroadcastStream, ReceiverStream};
use tokio_stream::StreamExt;

const INDEX_HTML: &str = include_str!("../web/index.html");
const CA_PAGE_HTML: &str = include_str!("../web/ca.html");
const TLS_HINTS_JS: &str = include_str!("../web/tls-hints.js");
const CURL_JS: &str = include_str!("../web/curl.js");
const GATEWAY_UI_JS: &str = include_str!("../web/gateway-ui.js");

#[derive(Clone)]
pub struct WebState {
    pub store: Arc<Store>,
    pub events: broadcast::Sender<String>,
    pub rules: Arc<RwLock<Rules>>,
    pub rules_path: PathBuf,
    pub ca_pem: Arc<String>,
    pub setup: Arc<SetupInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupInfo {
    pub platform: &'static str,
    pub data_dir: String,
    pub passthrough_path: String,
    pub gateway_supported: bool,
    pub lan_ip: String,
    pub quic_policy: String,
    pub proxy_port: u16,
    pub transparent_port: u16,
    pub web_port: u16,
    pub ca_port: u16,
    pub ca_url: String,
    pub ca_page_url: String,
    pub gateway_active: bool,
}

pub async fn serve(state: WebState, addr: SocketAddr) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/", get(index))
        .route("/curl.js", get(curl_js))
        .route("/gateway-ui.js", get(gateway_ui_js))
        .route("/ca.crt", get(ca_cert))
        .route("/api/setup", get(setup))
        .route("/api/gateway/status", get(gateway_status))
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
        format!("<p><strong>Mode 2 · Gateway (macOS Beta)</strong>: Rust WireGuard is the preferred opt-in path (no root/TUN/pf/sing-box) and needs an explicit WireGuard config/QR; SingBox Beta compatibility requires a separately installed sing-box and root. Follow the Gateway setup guide in the local Web UI and leave Wi-Fi automatic before the gateway is running. Gateway address for compatibility mode: <code>{}</code>.</p>", setup.lan_ip)
    } else {
        String::new()
    };
    let body = CA_PAGE_HTML
        .replace(
            "{{PROXY}}",
            &format!("{}:{}", setup.lan_ip, setup.proxy_port),
        )
        .replace("{{CA_URL}}", &setup.ca_url)
        .replace("{{GATEWAY_SECTION}}", &gateway_section);
    Html(body)
}

async fn ca_cert(State(state): State<WebState>) -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/x-x509-ca-cert; charset=utf-8",
            ),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"proxybot-ca.crt\"",
            ),
        ],
        state.ca_pem.as_bytes().to_vec(),
    )
        .into_response()
}

async fn setup(State(state): State<WebState>) -> Json<SetupInfo> {
    Json((*state.setup).clone())
}

async fn gateway_status(State(state): State<WebState>) -> Json<crate::gateway_ui::GatewayUiStatus> {
    Json(crate::gateway_ui::current_status(std::path::Path::new(
        &state.setup.data_dir,
    )))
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
) -> Result<Json<RequestPage>, (StatusCode, String)> {
    let cursor = match query
        .cursor
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(raw) => Some(
            PageCursor::parse(raw)
                .ok_or_else(|| (StatusCode::BAD_REQUEST, "invalid cursor".to_string()))?,
        ),
        None => None,
    };
    let limit = query.limit.unwrap_or(200);
    state
        .store
        .list_page(&query.filter, limit, cursor)
        .map(Json)
        .map_err(internal_error)
}

async fn sources(
    State(state): State<WebState>,
) -> Result<Json<crate::store::SourceGroups>, (StatusCode, String)> {
    state.store.sources().map(Json).map_err(internal_error)
}

fn registry_error(error: anyhow::Error) -> (StatusCode, String) {
    let message = format!("{error:#}");
    let status = if message.contains("not found") {
        StatusCode::NOT_FOUND
    } else if message.contains("already in use") {
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, message)
}

async fn registry_devices(
    State(state): State<WebState>,
) -> Result<Json<Vec<DeviceRecord>>, (StatusCode, String)> {
    state
        .store
        .device_registry()
        .list_devices()
        .map(Json)
        .map_err(registry_error)
}

async fn registry_device(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    match state.store.device_registry().get_device(&id) {
        Ok(Some(device)) => Ok(Json(device)),
        Ok(None) => Err((StatusCode::NOT_FOUND, format!("device not found: {id}"))),
        Err(error) => Err(registry_error(error)),
    }
}

#[derive(Deserialize)]
struct RenameDeviceRequest {
    display_name: String,
    #[serde(default)]
    notes: Option<String>,
}

async fn registry_rename(
    State(state): State<WebState>,
    Path(id): Path<String>,
    Json(body): Json<RenameDeviceRequest>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    state
        .store
        .device_registry()
        .rename_device(&id, &body.display_name, body.notes.as_deref())
        .map(Json)
        .map_err(registry_error)
}

async fn registry_revoke(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<DeviceRecord>, (StatusCode, String)> {
    state
        .store
        .device_registry()
        .revoke_device(&id)
        .map(Json)
        .map_err(registry_error)
}

async fn registry_delete(
    State(state): State<WebState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let deleted = state
        .store
        .device_registry()
        .delete_device(&id)
        .map_err(registry_error)?;
    if !deleted {
        return Err((StatusCode::NOT_FOUND, format!("device not found: {id}")));
    }
    Ok(Json(serde_json::json!({"deleted": true, "device_id": id})))
}

async fn detail(
    State(state): State<WebState>,
    Path(id): Path<i64>,
) -> Result<Response, (StatusCode, String)> {
    match state.store.detail(id).map_err(internal_error)? {
        Some(detail) => Ok(Json(detail).into_response()),
        None => Err((StatusCode::NOT_FOUND, "request not found".into())),
    }
}

#[derive(Deserialize)]
struct StreamEnvelope {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    request: Option<RequestSummary>,
}

/// Apply the same filter contract as `/api/requests` to a live SSE envelope.
/// WebSocket notifications are not request rows and always pass through.
fn filter_stream_event(filter: &ListFilter, raw: &str) -> Option<String> {
    match serde_json::from_str::<StreamEnvelope>(raw) {
        Ok(envelope) if envelope.kind == "request" => envelope
            .request
            .as_ref()
            .filter(|request| filter.matches(request))
            .map(|_| raw.to_string()),
        Ok(_) => Some(raw.to_string()),
        Err(_) => None,
    }
}

async fn stream(
    State(state): State<WebState>,
    Query(filter): Query<ListFilter>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let receiver = state.events.subscribe();
    let stream = BroadcastStream::new(receiver).filter_map(move |item| {
        item.ok()
            .and_then(|message| filter_stream_event(&filter, &message))
            .map(|message| Ok(Event::default().event("request").data(message)))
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
    let parsed = Rules::parse(&body)
        .map_err(|error| (StatusCode::BAD_REQUEST, format!("invalid rules: {error}")))?;
    std::fs::write(&state.rules_path, &body).map_err(|error| internal_error(error.into()))?;
    *state.rules.write().await = parsed;
    Ok((StatusCode::OK, "rules updated").into_response())
}

#[derive(Deserialize)]
struct HarQuery {
    #[serde(flatten)]
    filter: ListFilter,
    limit: Option<usize>,
}

fn validate_har_query(query: &HarQuery) -> Result<Option<usize>, (StatusCode, String)> {
    if query.limit == Some(0) {
        return Err((StatusCode::BAD_REQUEST, "limit must be positive".into()));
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

    fn send_error(mut self, error: anyhow::Error) {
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
        .map_err(internal_error)
}

async fn clear(State(state): State<WebState>) -> Result<StatusCode, (StatusCode, String)> {
    state.store.clear().map_err(internal_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WsQuery {
    host: Option<String>,
    limit: Option<usize>,
}

async fn tls_hosts(
    State(state): State<WebState>,
) -> Result<Json<Vec<TlsHost>>, (StatusCode, String)> {
    state.store.tls_hosts().map(Json).map_err(internal_error)
}

async fn ws_hosts(
    State(state): State<WebState>,
) -> Result<Json<Vec<WsHost>>, (StatusCode, String)> {
    state.store.ws_hosts().map(Json).map_err(internal_error)
}

async fn ws_frames(
    State(state): State<WebState>,
    Query(query): Query<WsQuery>,
) -> Result<Json<Vec<WsFrameRecord>>, (StatusCode, String)> {
    let host = query.host.unwrap_or_default();
    if host.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let limit = query.limit.unwrap_or(500).clamp(1, 2000);
    state
        .store
        .ws_frames(&host, limit)
        .map(Json)
        .map_err(internal_error)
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

fn internal_error(error: anyhow::Error) -> (StatusCode, String) {
    tracing::error!(%error, "web API error");
    (StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
            platform: "windows",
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
        let store = Arc::new(Store::open(&dir.join("history.sqlite")).unwrap());
        let (events, _) = broadcast::channel::<String>(32);
        let rules_path = dir.join("rules").join("apps.yaml");
        let setup = Arc::new(SetupInfo {
            platform: "macos",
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
        });
        WebState {
            store,
            events,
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
        let Json(status) = gateway_status(State(state.clone())).await;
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
        let wg = match state
            .store
            .device_registry()
            .observe_verified(&wg_verified, now)
            .unwrap()
        {
            DeviceResolution::Active(record) => record,
            other => panic!("expected active WireGuard record, got {other:?}"),
        };
        let tun_verified = signer
            .issue_verified(
                HandoffPeer::tun_source_ip("192.0.2.10".parse().unwrap(), Some("Tablet".into())),
                now,
            )
            .unwrap();
        let tun = match state
            .store
            .device_registry()
            .observe_verified(&tun_verified, now)
            .unwrap()
        {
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
        assert_eq!(deleted["deleted"], true);
        assert_eq!(deleted["device_id"], wg.device_id);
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
}
