//! Capture handler: turns hudsucker HTTP exchanges and WebSocket frames into
//! persisted records and live web events.

use crate::gateway_handoff::{HandoffPeer, HandoffRuntime, VerifiedHandoff, HANDOFF_HEADER};
use crate::rules::Rules;
use crate::store::{Captured, RequestSummary, Store, WsFrameInput, MAX_BODY_BYTES};
use http_body_util::{BodyExt, Full};
use hudsucker::hyper::body::{Body as HttpBody, Bytes, Frame, SizeHint};
use hudsucker::hyper::header::{
    ACCEPT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HOST, TRANSFER_ENCODING,
};
use hudsucker::hyper::http::uri::Authority;
use hudsucker::hyper::{Request, Response, Uri, Version};
use hudsucker::tokio_tungstenite::tungstenite::Message;
use hudsucker::{
    Body, HttpContext, HttpHandler, RequestOrResponse, WebSocketContext, WebSocketHandler,
};
use std::io::Read;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, mpsc, RwLock};

#[derive(Clone)]
pub(crate) struct ClientIdentity {
    client_ip: String,
    connection_id: String,
    identity_source: String,
    confidence: String,
    device_id: Option<String>,
}

pub struct CaptureState {
    pub store: Arc<Store>,
    pub events: broadcast::Sender<String>,
    pub rules: Arc<RwLock<Rules>>,
    /// Host suffixes that are forwarded without TLS interception (pinned apps).
    pub passthrough: Arc<RwLock<Vec<String>>>,
    /// Authenticated gateway handoff verifier / in-memory R2 registry.
    pub handoff: HandoffRuntime,
}

/// Metadata learned on a CONNECT request for the connection it owns.
///
/// Hudsucker clones the handler once per accepted connection and again for
/// each request served on that connection. A CONNECT handler is moved into the
/// upgraded stream and cloned for every tunneled request, so storing metadata
/// on the handler scopes it to the connection without a process-wide table.
/// No entry can outlive its connection or be reused by a later connection that
/// happens to get the same client `SocketAddr`.
#[derive(Clone, Default)]
struct ConnectionMetadata {
    /// SNI observed in this connection's TLS ClientHello. TUN/SOCKS CONNECT
    /// paths can only put an IP in CONNECT; the SNI is needed to make Hudsucker
    /// forward upstream with the domain (upstream certificate verification).
    sni: Option<String>,
    /// Provenance from an authenticated gateway handoff (never raw headers).
    source_type: Option<String>,
    /// Typed identity supplied by a verified handoff on CONNECT or trusted
    /// in-memory R2 delivery.
    identity: Option<ClientIdentity>,
}

pub struct CaptureHandler {
    state: Arc<CaptureState>,
    pending: Option<Pending>,
    connection: ConnectionMetadata,
}

struct Pending {
    ts_ms: i64,
    client_ip: Option<String>,
    source_type: String,
    peer_ip: Option<String>,
    device_id: Option<String>,
    connection_id: Option<String>,
    identity_source: String,
    confidence: String,
    scheme: String,
    method: String,
    host: String,
    path: String,
    app: Option<String>,
    app_source: Option<String>,
    req_headers: Vec<(String, String)>,
    req_body: Option<Vec<u8>>,
    req_truncated: bool,
    req_body_state: String,
    started: Instant,
}

impl Clone for CaptureHandler {
    fn clone(&self) -> Self {
        // Hudsucker clones the handler per connection and per request. Copy the
        // CONNECT-scoped metadata so tunneled requests inherit it, but never
        // copy `pending`: request/response correlation stays per request.
        Self {
            state: self.state.clone(),
            pending: None,
            connection: self.connection.clone(),
        }
    }
}

impl CaptureHandler {
    pub fn new(state: Arc<CaptureState>) -> Self {
        Self {
            state,
            pending: None,
            connection: ConnectionMetadata::default(),
        }
    }

    /// Direct trusted transport handoff (R2 WireGuard interface): preload a
    /// typed, already-verified peer context for this connection without HTTP
    /// headers. The current sing-box transport uses the authenticated handoff
    /// header instead; R2 can call this per connection or deliver through
    /// `CaptureState::handoff.register_in_memory`.
    #[allow(dead_code)]
    pub fn with_verified_handoff(state: Arc<CaptureState>, verified: VerifiedHandoff) -> Self {
        let identity = resolve_verified_identity(&state, &verified, "in-memory-handoff");
        let connection = ConnectionMetadata {
            source_type: Some(verified.source_type().into()),
            identity,
            ..ConnectionMetadata::default()
        };
        Self {
            state,
            pending: None,
            connection,
        }
    }
}

fn identity_from_verified(
    verified: &VerifiedHandoff,
    connection_id: &str,
) -> Option<ClientIdentity> {
    // Unknown has neither address; TUN carries a source IP and WireGuard
    // carries a tunnel address, so the typed context maps without ambiguity.
    let client_ip = verified.client_ip().or_else(|| verified.tunnel_addr())?;
    Some(ClientIdentity {
        client_ip: client_ip.to_string(),
        connection_id: connection_id.to_string(),
        identity_source: verified.identity_source().as_str().into(),
        confidence: verified.confidence().as_str().into(),
        device_id: None,
    })
}

/// Resolve the typed handoff into a registry device without ever guessing from
/// source IP reuse, host, port or time. Revoked devices are deliberately
/// demoted to unknown capture identity (no device_id, no confirmed marker).
fn resolve_verified_identity(
    state: &Arc<CaptureState>,
    verified: &VerifiedHandoff,
    connection_id: &str,
) -> Option<ClientIdentity> {
    let mut identity = identity_from_verified(verified, connection_id)?;
    match state
        .store
        .device_registry()
        .observe_verified(verified, now_ms())
    {
        Ok(crate::device_registry::DeviceResolution::Active(device)) => {
            identity.device_id = Some(device.device_id);
        }
        Ok(crate::device_registry::DeviceResolution::Revoked(_)) => return None,
        Ok(crate::device_registry::DeviceResolution::Unknown) => {}
        Err(error) => {
            tracing::warn!(%error, "device registry observation failed; leaving request unregistered");
        }
    }
    Some(identity)
}

impl HttpHandler for CaptureHandler {
    fn should_intercept_tls(
        &mut self,
        ctx: &HttpContext,
        client_hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> impl std::future::Future<Output = bool> + Send {
        let state = self.state.clone();
        let host = client_hello.server_name().map(str::to_string);
        let client_ip = ctx.client_addr.ip().to_string();
        if let Some(host) = host.as_ref() {
            self.connection.sni = Some(host.clone());
        }
        async move {
            let Some(host) = host else {
                return true;
            };
            let passthrough = {
                let list = state.passthrough.read().await;
                is_passthrough(&list, &host)
            };
            if let Err(error) =
                state
                    .store
                    .insert_tls_attempt(now_ms(), &host, Some(&client_ip), passthrough)
            {
                tracing::warn!(%error, "failed to persist TLS attempt");
            }
            if passthrough {
                tracing::info!(%host, "TLS passthrough (configured host suffix)");
                false
            } else {
                true
            }
        }
    }

    fn handle_request(
        &mut self,
        ctx: &HttpContext,
        mut req: Request<Body>,
    ) -> impl std::future::Future<Output = RequestOrResponse> + Send {
        let state = self.state.clone();
        let client_ip = ctx.client_addr.ip().to_string();
        let handoff_token = req
            .headers()
            .get(HANDOFF_HEADER)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        // Never let external clients inject identity metadata or legacy
        // X-ProxyBot-* markers. Only the authenticated handoff header (or a
        // typed in-memory R2 handoff) may establish gateway provenance.
        let header_names: Vec<_> = req
            .headers()
            .keys()
            .filter(|name| {
                name.as_str()
                    .to_ascii_lowercase()
                    .starts_with("x-proxybot-")
            })
            .cloned()
            .collect();
        for name in header_names {
            req.headers_mut().remove(name);
        }
        let is_connect = req.method() == hudsucker::hyper::Method::CONNECT;
        if ctx.client_addr.ip().is_loopback() {
            let verified = handoff_token
                .as_deref()
                .and_then(|token| state.handoff.verify_token(token, now_ms()).ok())
                .or_else(|| {
                    state
                        .handoff
                        .take_in_memory(&ctx.client_addr.to_string(), now_ms())
                });
            if let Some(verified) = verified {
                // Verified gateway provenance only. CONNECT establishes the
                // shared tunnel identity for subsequent tunneled requests.
                // A transport-confirmed WireGuard peer is also safe for
                // plain HTTP/80 because every stream is keyed by the
                // authenticated handshake; TUN/sing-box HTTP/80 handed to us
                // as gateway/unknown stays unknown.
                self.connection.source_type = Some(verified.source_type().into());
                if is_connect
                    || matches!(verified.peer(), HandoffPeer::WireGuardPeer { .. })
                {
                    self.connection.identity =
                        resolve_verified_identity(&state, &verified, &ctx.client_addr.to_string());
                }
            }
        }
        let source_type = self
            .connection
            .source_type
            .clone()
            .unwrap_or_else(|| "local_proxy".to_string());
        let identity = self.connection.identity.clone();
        let sni = self.connection.sni.clone();
        let headers: Vec<(String, String)> = req
            .headers()
            .iter()
            .map(|(name, value)| {
                (
                    name.as_str().to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        let method = req.method().as_str().to_string();

        // Ask upstream for uncompressed bodies so the inspector shows JSON/text
        // rather than gzip. This is a normal MITM debugging trade-off.
        req.headers_mut().insert(
            ACCEPT_ENCODING,
            hudsucker::hyper::header::HeaderValue::from_static("identity"),
        );

        async move {
            if is_connect {
                return RequestOrResponse::Request(req);
            }

            // TUN/SOCKS CONNECTs only carry an IP. If a TLS ClientHello exposed
            // the real SNI, rewrite the request authority so Hudsucker forwards
            // upstream with the domain and validates the upstream certificate
            // against that name.
            if let Some(sni) = sni {
                let current_host = req.uri().host().unwrap_or_default();
                let needs_rewrite =
                    current_host.is_empty() || current_host.parse::<IpAddr>().is_ok();
                if needs_rewrite {
                    let port = req.uri().port_u16().unwrap_or(443);
                    let mut parts = req.uri().clone().into_parts();
                    parts.scheme = Some("https".parse().expect("scheme"));
                    parts.authority =
                        Some(format!("{sni}:{port}").parse().expect("authority from SNI"));
                    if let Ok(uri) = Uri::from_parts(parts) {
                        *req.uri_mut() = uri;
                        if let Ok(value) = hudsucker::hyper::header::HeaderValue::from_str(
                            &format!("{sni}:{port}"),
                        ) {
                            req.headers_mut().insert(HOST, value);
                        }
                    }
                }
            }

            // Plain HTTP through CONNECT has no SNI. If the URI still points at
            // an IP but the Host header carries a domain, rewrite the authority
            // so Hudsucker connects upstream with the domain (and correct Host).
            let host_header = req
                .headers()
                .get(HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            if let Some(host_header) = host_header {
                if let Some(authority) = upstream_authority(req.uri(), &host_header) {
                    let scheme = req.uri().scheme_str().unwrap_or("http");
                    let mut parts = req.uri().clone().into_parts();
                    parts.scheme = Some(scheme.parse().expect("scheme"));
                    parts.authority = Some(authority);
                    if let Ok(uri) = Uri::from_parts(parts) {
                        *req.uri_mut() = uri;
                    }
                }
            }

            let (host, path, scheme) = request_target(&req);
            let app = {
                let rules = state.rules.read().await;
                rules.classify(&host)
            };
            let (head, body) = req.into_parts();
            let (body, mut captured, truncated, req_body_state) =
                capture_body(body, &head.headers, head.version).await;
            let mut headers = headers;
            if let Some(bytes) = captured.as_mut() {
                if let Some(encoding) = content_encoding(&head.headers) {
                    if let Some(decoded) = decode_content(bytes, &encoding) {
                        *bytes = decoded;
                        headers.push(("x-proxybot-decoded-from".into(), encoding));
                    }
                }
            }
            let req = Request::from_parts(head, body);
            self.pending = Some(Pending {
                ts_ms: now_ms(),
                client_ip: identity
                    .as_ref()
                    .map(|identity| identity.client_ip.clone())
                    .or_else(|| {
                        if source_type == "gateway" {
                            None
                        } else {
                            Some(client_ip.clone())
                        }
                    }),
                source_type,
                peer_ip: Some(client_ip.clone()),
                device_id: identity
                    .as_ref()
                    .and_then(|identity| identity.device_id.clone()),
                connection_id: identity
                    .as_ref()
                    .map(|identity| identity.connection_id.clone())
                    .or(Some(client_ip)),
                identity_source: identity
                    .as_ref()
                    .map(|identity| identity.identity_source.clone())
                    .unwrap_or_else(|| "unknown".into()),
                confidence: identity
                    .as_ref()
                    .map(|identity| identity.confidence.clone())
                    .unwrap_or_else(|| "unknown".into()),
                scheme,
                method,
                host,
                path,
                app: app.as_ref().map(|(app, _)| app.clone()),
                app_source: app.map(|(_, source)| source.to_string()),
                req_headers: headers,
                req_body: captured,
                req_truncated: truncated,
                req_body_state: req_body_state.into(),
                started: Instant::now(),
            });
            RequestOrResponse::Request(req)
        }
    }

    fn handle_response(
        &mut self,
        _ctx: &HttpContext,
        res: Response<Body>,
    ) -> impl std::future::Future<Output = Response<Body>> + Send {
        let pending = self.pending.take();
        let state = self.state.clone();

        async move {
            let Some(pending) = pending else {
                return res;
            };
            let status = res.status().as_u16();
            let resp_headers: Vec<(String, String)> = res
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_string(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let content_type = res
                .headers()
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            let (parts, body) = res.into_parts();
            let response_encoding = content_encoding(&parts.headers);

            // Tee every response body: forward bytes unchanged while buffering up
            // to MAX_BODY_BYTES for the inspector. This covers chunked responses
            // and unknown lengths without breaking large downloads.
            let (tx, mut rx) = mpsc::unbounded_channel::<BodyCapture>();
            let tee = TeeBody::new(body, MAX_BODY_BYTES, tx);
            let res = Response::from_parts(parts, Body::from(tee.boxed()));

            let duration_ms = Some(pending.started.elapsed().as_millis() as u64);
            let captured = Captured {
                ts_ms: pending.ts_ms,
                client_ip: pending.client_ip,
                source_type: pending.source_type,
                peer_ip: pending.peer_ip,
                device_id: pending.device_id,
                connection_id: pending.connection_id,
                identity_source: pending.identity_source,
                confidence: pending.confidence,
                scheme: pending.scheme,
                method: pending.method,
                host: pending.host,
                path: pending.path,
                status: Some(status),
                duration_ms,
                app: pending.app,
                app_source: pending.app_source,
                req_headers: pending.req_headers,
                req_body: pending.req_body,
                req_truncated: pending.req_truncated,
                req_body_state: pending.req_body_state,
                resp_headers,
                resp_body: None,
                resp_truncated: false,
                content_type,
                error: None,
            };
            let stored_resp_headers = captured.resp_headers.clone();
            match state.store.insert(&captured) {
                Ok(summary) => {
                    if let Ok(json) = serde_json::to_string(&Envelope {
                        kind: "request",
                        request: summary.clone(),
                    }) {
                        let _ = state.events.send(json);
                    }
                    let store = state.store.clone();
                    let mut headers = stored_resp_headers.clone();
                    tokio::spawn(async move {
                        if let Some(capture) = rx.recv().await {
                            let mut bytes = capture.bytes;
                            if let Some(encoding) = response_encoding.as_deref() {
                                if let Some(decoded) = decode_content(&bytes, encoding) {
                                    bytes = decoded;
                                    headers.push((
                                        "x-proxybot-decoded-from".into(),
                                        encoding.to_string(),
                                    ));
                                }
                            }
                            if let Err(error) = store.update_response_body(
                                summary.id,
                                &bytes,
                                capture.truncated,
                                &headers,
                            ) {
                                tracing::warn!(%error, "failed to persist response body");
                            }
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "failed to persist captured request"),
            }

            res
        }
    }
}

impl WebSocketHandler for CaptureHandler {
    fn handle_message(
        &mut self,
        ctx: &WebSocketContext,
        message: Message,
    ) -> impl std::future::Future<Output = Option<Message>> + Send {
        let state = self.state.clone();
        let meta = ws_meta(ctx);
        let (opcode, size, encoding, payload, truncated) = ws_payload(&message);

        async move {
            if let Some(meta) = meta {
                let frame = WsFrameInput {
                    ts_ms: now_ms(),
                    host: meta.host.clone(),
                    client_ip: meta.client_ip,
                    direction: meta.direction.to_string(),
                    opcode,
                    size,
                    encoding,
                    payload,
                    truncated,
                };
                if let Err(error) = state.store.insert_ws_frame(&frame) {
                    tracing::warn!(%error, "failed to persist WebSocket frame");
                } else {
                    let event = serde_json::json!({
                        "type": "ws",
                        "host": frame.host,
                    });
                    let _ = state.events.send(event.to_string());
                }
            }
            Some(message)
        }
    }
}

struct BodyCapture {
    bytes: Vec<u8>,
    truncated: bool,
}

/// A body wrapper that forwards frames and records up to `cap` bytes.
struct TeeBody {
    // Mutex makes the body `Sync` (required by http-body-util's `boxed`), and
    // `Pin<Box<_>>` keeps the inner body pollable without an `Unpin` bound.
    inner: Mutex<Option<Pin<Box<Body>>>>,
    buffer: Vec<u8>,
    truncated: bool,
    cap: usize,
    sink: Option<mpsc::UnboundedSender<BodyCapture>>,
}

impl TeeBody {
    fn new(inner: Body, cap: usize, sink: mpsc::UnboundedSender<BodyCapture>) -> Self {
        Self {
            inner: Mutex::new(Some(Box::pin(inner))),
            buffer: Vec::new(),
            truncated: false,
            cap,
            sink: Some(sink),
        }
    }

    fn finish(&mut self) {
        if let Some(sink) = self.sink.take() {
            let _ = sink.send(BodyCapture {
                bytes: std::mem::take(&mut self.buffer),
                truncated: self.truncated,
            });
        }
    }
}

impl HttpBody for TeeBody {
    type Data = Bytes;
    type Error = hudsucker::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let mut guard = this.inner.lock().expect("tee body mutex poisoned");
        let Some(inner) = guard.as_mut() else {
            return Poll::Ready(None);
        };
        let result = inner.as_mut().poll_frame(cx);
        match &result {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let remaining = this.cap.saturating_sub(this.buffer.len());
                    if data.len() > remaining {
                        this.truncated = true;
                    }
                    this.buffer
                        .extend_from_slice(&data[..data.len().min(remaining)]);
                }
            }
            Poll::Ready(Some(Err(_))) | Poll::Ready(None) => {
                guard.take();
                drop(guard);
                this.finish();
            }
            Poll::Pending => {}
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        let guard = self.inner.lock().expect("tee body mutex poisoned");
        guard
            .as_ref()
            .map(|inner| inner.is_end_stream())
            .unwrap_or(true)
    }

    fn size_hint(&self) -> SizeHint {
        let guard = self.inner.lock().expect("tee body mutex poisoned");
        guard
            .as_ref()
            .map(|inner| inner.size_hint())
            .unwrap_or_default()
    }
}

impl Drop for TeeBody {
    fn drop(&mut self) {
        self.finish();
    }
}

#[derive(serde::Serialize)]
struct Envelope<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    request: RequestSummary,
}

struct WsMeta {
    host: String,
    client_ip: Option<String>,
    direction: &'static str,
}

fn ws_meta(ctx: &WebSocketContext) -> Option<WsMeta> {
    match ctx {
        WebSocketContext::ClientToServer { src, dst, .. } => Some(WsMeta {
            host: dst.host().unwrap_or("unknown").to_string(),
            client_ip: Some(src.ip().to_string()),
            direction: "c2s",
        }),
        WebSocketContext::ServerToClient { src, dst, .. } => Some(WsMeta {
            host: src.host().unwrap_or("unknown").to_string(),
            client_ip: Some(dst.ip().to_string()),
            direction: "s2c",
        }),
    }
}

const WS_PAYLOAD_CAP: usize = 32 * 1024;

fn ws_payload(message: &Message) -> (u8, usize, String, String, bool) {
    match message {
        Message::Text(text) => {
            let raw = text.as_bytes();
            (
                1,
                raw.len(),
                "utf8".into(),
                String::from_utf8_lossy(&raw[..raw.len().min(WS_PAYLOAD_CAP)]).into_owned(),
                raw.len() > WS_PAYLOAD_CAP,
            )
        }
        Message::Binary(bytes) => (
            2,
            bytes.len(),
            "hex".into(),
            hex_prefix(bytes, WS_PAYLOAD_CAP),
            bytes.len() > WS_PAYLOAD_CAP,
        ),
        Message::Ping(bytes) => (
            9,
            bytes.len(),
            "hex".into(),
            hex_prefix(bytes, WS_PAYLOAD_CAP),
            bytes.len() > WS_PAYLOAD_CAP,
        ),
        Message::Pong(bytes) => (
            10,
            bytes.len(),
            "hex".into(),
            hex_prefix(bytes, WS_PAYLOAD_CAP),
            bytes.len() > WS_PAYLOAD_CAP,
        ),
        Message::Close(_) => (8, 0, "utf8".into(), String::new(), false),
        Message::Frame(frame) => {
            let payload = frame.payload();
            (
                0,
                payload.len(),
                "hex".into(),
                hex_prefix(payload, WS_PAYLOAD_CAP),
                payload.len() > WS_PAYLOAD_CAP,
            )
        }
    }
}

fn hex_prefix(bytes: &[u8], cap: usize) -> String {
    let bytes = &bytes[..bytes.len().min(cap)];
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn request_target(req: &Request<Body>) -> (String, String, String) {
    let host = req
        .uri()
        .host()
        .map(str::to_string)
        .or_else(|| {
            req.headers()
                .get(HOST)
                .and_then(|value| value.to_str().ok())
                .map(|value| value.split(':').next().unwrap_or(value).to_string())
        })
        .unwrap_or_default();
    let path = req
        .uri()
        .path_and_query()
        .map(|value| value.as_str().to_string())
        .unwrap_or_else(|| "/".to_string());
    let scheme = req.uri().scheme_str().unwrap_or("https").to_string();
    (host, path, scheme)
}

fn upstream_authority(uri: &Uri, host_header: &str) -> Option<Authority> {
    if uri.host()?.parse::<IpAddr>().is_err() {
        return None;
    }
    let host: Authority = host_header.parse().ok()?;
    if host.host().parse::<IpAddr>().is_ok() {
        return None;
    }
    let port = host
        .port_u16()
        .or_else(|| uri.port_u16())
        .unwrap_or_else(|| {
            if uri.scheme_str() == Some("https") {
                443
            } else {
                80
            }
        });
    format!("{}:{port}", host.host()).parse().ok()
}

async fn capture_body(
    body: Body,
    headers: &hudsucker::hyper::HeaderMap,
    version: Version,
) -> (Body, Option<Vec<u8>>, bool, &'static str) {
    let length = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    let has_content_length = headers.contains_key(CONTENT_LENGTH);
    let has_transfer_encoding = headers.contains_key(TRANSFER_ENCODING);
    // For HTTP/1.x, no Content-Length and no Transfer-Encoding means there is
    // no message body. HTTP/2 can carry DATA without either header, so treat
    // its body presence as unknown rather than claiming "no body".
    let body_may_exist = match length {
        Some(0) => false,
        Some(_) => true,
        None if has_content_length || has_transfer_encoding => true,
        None => {
            version != Version::HTTP_11
                && version != Version::HTTP_10
                && version != Version::HTTP_09
        }
    };
    if !body_may_exist {
        return (body, None, false, "none");
    }
    let should_capture = matches!(length, Some(len) if len > 0 && len <= MAX_BODY_BYTES);
    if !should_capture {
        // The request declares a body (or may carry one over HTTP/2) but this
        // capture path cannot prove it has all of it. Refuse to let the UI
        // copy a command that silently drops the body.
        return (body, None, true, "unavailable");
    }

    match body.collect().await {
        Ok(collected) => {
            let bytes: Bytes = collected.to_bytes();
            let truncated = bytes.len() > MAX_BODY_BYTES;
            let body_bytes = bytes.slice(..bytes.len().min(MAX_BODY_BYTES));
            (
                Body::from(Full::new(body_bytes.clone())),
                Some(body_bytes.to_vec()),
                truncated,
                if truncated { "truncated" } else { "complete" },
            )
        }
        Err(error) => {
            tracing::warn!(%error, "failed to buffer exchange body; forwarding empty body");
            (Body::empty(), None, true, "unavailable")
        }
    }
}

fn is_passthrough(list: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.iter().any(|suffix| {
        let suffix = suffix.trim().trim_start_matches("*.").to_ascii_lowercase();
        !suffix.is_empty() && (host == suffix || host.ends_with(&format!(".{suffix}")))
    })
}

fn content_encoding(headers: &hudsucker::hyper::HeaderMap) -> Option<String> {
    headers
        .get(hudsucker::hyper::header::CONTENT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty() && value != "identity")
}

fn decode_content(bytes: &[u8], encoding: &str) -> Option<Vec<u8>> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let mut output = Vec::new();
    match encoding {
        "gzip" | "x-gzip" => {
            let mut decoder = flate2::read::GzDecoder::new(bytes);
            decoder.by_ref().take(LIMIT).read_to_end(&mut output).ok()?;
        }
        "deflate" => {
            let mut decoder = flate2::read::ZlibDecoder::new(bytes);
            decoder.by_ref().take(LIMIT).read_to_end(&mut output).ok()?;
        }
        "br" => {
            let mut decoder = brotli::Decompressor::new(bytes, 4096);
            decoder.by_ref().take(LIMIT).read_to_end(&mut output).ok()?;
        }
        _ => return None,
    }
    Some(output)
}

#[cfg(test)]
mod authority_tests {
    use super::*;

    #[test]
    fn ip_host_with_port_does_not_rewrite_upstream() {
        let uri: Uri = "http://127.0.0.1:19080/".parse().unwrap();
        assert!(upstream_authority(&uri, "127.0.0.1:19080").is_none());
    }

    #[test]
    fn domain_host_with_port_is_not_duplicated() {
        let uri: Uri = "http://127.0.0.1:19080/".parse().unwrap();
        assert_eq!(
            upstream_authority(&uri, "example.test:19081")
                .unwrap()
                .as_str(),
            "example.test:19081"
        );
    }

    #[test]
    fn malformed_host_never_rewrites_upstream() {
        let uri: Uri = "http://127.0.0.1:19080/".parse().unwrap();
        assert!(upstream_authority(&uri, "bad host").is_none());
    }
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    use crate::ca;
    use crate::gateway_handoff::{
        HandoffPeer, HandoffRuntime, HandoffSigner, HANDOFF_HEADER_CANONICAL,
    };
    use crate::rules::Rules;
    use crate::store::ListFilter;
    use hudsucker::certificate_authority::RcgenAuthority;
    use hudsucker::Proxy;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    fn temp_store_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "proxybot-capture-{name}-{}-{nanos}.sqlite",
            std::process::id()
        ))
    }

    struct TestProxy {
        addr: std::net::SocketAddr,
        store: Arc<Store>,
        state: Arc<CaptureState>,
        path: PathBuf,
        handoff_path: PathBuf,
        signer: HandoffSigner,
        task: tokio::task::JoinHandle<()>,
    }

    impl TestProxy {
        async fn start(name: &str) -> Self {
            let path = temp_store_path(name);
            let handoff_path = path.with_extension("handoff.json");
            let signer =
                HandoffSigner::generate_instance_lifetime("capture-test-instance", 1, "test-net")
                    .unwrap();
            signer.write_key_file(&handoff_path, None).unwrap();
            let store = Arc::new(Store::open(&path).unwrap());
            let (events, _) = broadcast::channel::<String>(64);
            let state = Arc::new(CaptureState {
                store: store.clone(),
                events,
                rules: Arc::new(RwLock::new(Rules::default())),
                passthrough: Arc::new(RwLock::new(Vec::new())),
                handoff: HandoffRuntime::with_key_file(&handoff_path),
            });
            let ca_dir = path.with_extension("ca");
            let material = ca::load_or_create(&ca_dir).unwrap();
            let issuer = ca::issuer(&material).unwrap();
            let authority = RcgenAuthority::new(
                issuer,
                30 * 24 * 3600,
                hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
            );
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let proxy = Proxy::builder()
                .with_listener(listener)
                .with_ca(authority)
                .with_rustls_connector(hudsucker::rustls::crypto::aws_lc_rs::default_provider())
                .with_http_handler(CaptureHandler::new(state.clone()))
                .with_websocket_handler(CaptureHandler::new(state.clone()))
                .build()
                .unwrap();
            let task = tokio::spawn(async move {
                let _ = proxy.start().await;
            });
            Self {
                addr,
                store,
                state,
                path,
                handoff_path,
                signer,
                task,
            }
        }

        fn sign_peer(&self, peer: HandoffPeer) -> String {
            self.signer.sign(peer).unwrap()
        }

        fn issue_verified(&self, peer: HandoffPeer) -> crate::gateway_handoff::VerifiedHandoff {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as i64;
            self.signer.issue_verified(peer, now).unwrap()
        }

        async fn wait_rows(&self, expected: usize) -> Vec<crate::store::RequestSummary> {
            for _ in 0..200 {
                let rows = self.store.list(&ListFilter::default()).unwrap();
                if rows.len() >= expected {
                    return rows;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!(
                "expected at least {expected} captured rows, got {}",
                self.store.list(&ListFilter::default()).unwrap().len()
            );
        }
    }

    impl Drop for TestProxy {
        fn drop(&mut self) {
            self.task.abort();
            let _ = std::fs::remove_file(&self.handoff_path);
            let _ = std::fs::remove_dir_all(self.path.with_extension("ca"));
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
            }
        }
    }

    async fn spawn_upstream() -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0_u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let body = format!("ok {path}");
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        addr
    }

    async fn read_headers(stream: &mut TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 1024];
        loop {
            let n = stream.read(&mut chunk).await.unwrap();
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&chunk[..n]);
            if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    async fn read_response(stream: &mut TcpStream) -> String {
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 2048];
        loop {
            match tokio::time::timeout(Duration::from_millis(300), stream.read(&mut chunk)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => bytes.extend_from_slice(&chunk[..n]),
                Ok(Err(_)) => break,
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    async fn raw_connect_request(
        proxy: std::net::SocketAddr,
        upstream: std::net::SocketAddr,
        extra_headers: &str,
        path: &str,
    ) -> TcpStream {
        let mut stream = TcpStream::connect(proxy).await.unwrap();
        let request =
            format!("CONNECT {upstream} HTTP/1.1\r\nHost: {upstream}\r\n{extra_headers}\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let head = read_headers(&mut stream).await;
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "proxy refused CONNECT: {head}"
        );
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: {upstream}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let response = read_response(&mut stream).await;
        assert!(
            response.contains("200 OK"),
            "unexpected tunneled response: {response}"
        );
        stream
    }

    fn reserve_loopback() -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        addr
    }

    async fn local_connect_get(
        proxy_addr: std::net::SocketAddr,
        local_addr: std::net::SocketAddr,
        upstream: std::net::SocketAddr,
        path: &str,
    ) -> String {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(local_addr).unwrap();
        let mut stream = socket.connect(proxy_addr).await.unwrap();
        stream
            .write_all(
                format!("CONNECT {upstream} HTTP/1.1\r\nHost: {upstream}\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        assert!(read_headers(&mut stream).await.starts_with("HTTP/1.1 200"));
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: {upstream}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let response = read_response(&mut stream).await;
        assert!(
            response.contains("200 OK"),
            "unexpected response: {response}"
        );
        response
    }

    async fn gateway_connect_request(
        proxy: std::net::SocketAddr,
        upstream: std::net::SocketAddr,
        handoff_token: Option<&str>,
        path: &str,
    ) -> TcpStream {
        let extra = handoff_token
            .map(|token| format!("{HANDOFF_HEADER_CANONICAL}: {token}\r\n"))
            .unwrap_or_default();
        raw_connect_request(proxy, upstream, &extra, path).await
    }

    #[tokio::test]
    async fn connect_metadata_is_connection_scoped_and_http_stays_unknown() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("scope").await;

        let tun_token = proxy.sign_peer(HandoffPeer::tun_source_ip(
            "192.168.3.190".parse().unwrap(),
            None,
        ));
        let _first =
            gateway_connect_request(proxy.addr, upstream, Some(&tun_token), "/first").await;
        proxy.wait_rows(1).await;

        // A high-frequency series of HTTP/80 requests through the transparent
        // adapter carry only an authenticated gateway-source (unknown) handoff
        // and must never inherit the previous connection's identity.
        let source_token = proxy.sign_peer(HandoffPeer::Unknown);
        for index in 0..25 {
            let mut stream = TcpStream::connect(proxy.addr).await.unwrap();
            let request = format!(
                "GET http://{upstream}/plain-{index} HTTP/1.1\r\nHost: {upstream}\r\n{HANDOFF_HEADER_CANONICAL}: {source_token}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let response = read_response(&mut stream).await;
            assert!(
                response.contains("200 OK"),
                "unexpected HTTP response: {response}"
            );
        }
        let rows = proxy.wait_rows(26).await;
        let first = rows.iter().find(|row| row.path == "/first").unwrap();
        assert_eq!(first.client_ip.as_deref(), Some("192.168.3.190"));
        assert_eq!(first.source_type, "gateway");
        assert_eq!(first.identity_source, "tun_source_ip");
        assert_eq!(first.confidence, "inferred");
        assert!(first
            .connection_id
            .as_deref()
            .is_some_and(|value| value.starts_with("127.0.0.1:")));
        assert_eq!(first.peer_ip.as_deref(), Some("127.0.0.1"));
        let inferred_device = first
            .device_id
            .clone()
            .expect("inferred TUN device is registered");
        let device = proxy
            .store
            .device_registry()
            .get_device(&inferred_device)
            .unwrap()
            .expect("inferred registry row exists");
        assert_eq!(device.identity_source, "tun_source_ip");
        assert_eq!(device.confidence, "inferred");
        assert_eq!(device.source_ip, Some("192.168.3.190".parse().unwrap()));
        assert_eq!(device.public_key, None);

        for row in rows.iter().filter(|row| row.path.starts_with("/plain-")) {
            assert_eq!(row.source_type, "gateway");
            assert_eq!(row.client_ip, None);
            assert_eq!(row.identity_source, "unknown");
            assert_eq!(row.confidence, "unknown");
            assert_eq!(row.device_id, None);
        }
    }

    #[tokio::test]
    async fn concurrent_connections_keep_their_own_identity() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("concurrent").await;
        let mut tokens = Vec::new();
        for index in 0..8 {
            let identity = format!("192.168.3.{}", 180 + index);
            let token =
                proxy.sign_peer(HandoffPeer::tun_source_ip(identity.parse().unwrap(), None));
            tokens.push((identity, token));
        }
        let mut tasks = Vec::new();
        for (index, (identity, token)) in tokens.into_iter().enumerate() {
            let addr = proxy.addr;
            tasks.push(tokio::spawn(async move {
                let path = format!("/client-{index}");
                let stream = gateway_connect_request(addr, upstream, Some(&token), &path).await;
                drop(stream);
                (path, identity)
            }));
        }
        let mut expected = Vec::new();
        for task in tasks {
            expected.push(task.await.unwrap());
        }
        let rows = proxy.wait_rows(expected.len()).await;
        for (path, identity) in expected {
            let row = rows.iter().find(|row| row.path == path).unwrap_or_else(|| {
                panic!("missing row for {path}");
            });
            assert_eq!(row.client_ip.as_deref(), Some(identity.as_str()));
            assert_eq!(row.identity_source, "tun_source_ip");
            assert_eq!(row.confidence, "inferred");
        }
    }

    #[tokio::test]
    async fn reused_client_address_does_not_inherit_connection_metadata() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("reuse").await;

        // Reserve a local port, then reuse the exact same client SocketAddr for a
        // second connection that must not inherit the first identity.
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local: std::net::SocketAddr = probe.local_addr().unwrap();
        drop(probe);

        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(local).unwrap();
        let token = proxy.sign_peer(HandoffPeer::tun_source_ip(
            "192.168.3.190".parse().unwrap(),
            None,
        ));
        let mut first = socket.connect(proxy.addr).await.unwrap();
        let connect = format!(
            "CONNECT {upstream} HTTP/1.1\r\nHost: {upstream}\r\n{HANDOFF_HEADER_CANONICAL}: {token}\r\n\r\n"
        );
        first.write_all(connect.as_bytes()).await.unwrap();
        assert!(read_headers(&mut first).await.starts_with("HTTP/1.1 200"));
        first
            .write_all(b"GET /reused-a HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        assert!(read_response(&mut first).await.contains("200 OK"));
        drop(first);
        proxy.wait_rows(1).await;
        tokio::time::sleep(Duration::from_millis(50)).await;

        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(local).unwrap();
        let mut second = socket.connect(proxy.addr).await.unwrap();
        second
            .write_all(
                format!("GET http://{upstream}/reused-b HTTP/1.1\r\nHost: {upstream}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        assert!(read_response(&mut second).await.contains("200 OK"));

        let rows = proxy.wait_rows(2).await;
        let first_row = rows.iter().find(|row| row.path == "/reused-a").unwrap();
        assert_eq!(first_row.client_ip.as_deref(), Some("192.168.3.190"));
        let second_row = rows.iter().find(|row| row.path == "/reused-b").unwrap();
        assert_eq!(second_row.source_type, "local_proxy");
        // local_proxy records its peer IP, but never the previous connection's
        // trusted client identity.
        assert_eq!(second_row.client_ip.as_deref(), Some("127.0.0.1"));
        assert_eq!(second_row.identity_source, "unknown");
        assert_eq!(second_row.confidence, "unknown");
        assert_eq!(second_row.connection_id.as_deref(), Some("127.0.0.1"));
    }

    #[tokio::test]
    async fn forged_legacy_and_tampered_handoffs_never_elevate_identity() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("forge").await;
        let valid_token = proxy.sign_peer(HandoffPeer::tun_source_ip(
            "192.168.3.190".parse().unwrap(),
            None,
        ));
        let legacy = "X-ProxyBot-Source: gateway\r\nX-ProxyBot-Client-IP: 192.168.3.190\r\nX-ProxyBot-Identity-Source: tun_source_ip\r\nX-ProxyBot-Confidence: confirmed\r\n";
        let _legacy = raw_connect_request(proxy.addr, upstream, legacy, "/legacy").await;
        let _bad_token = raw_connect_request(
            proxy.addr,
            upstream,
            &format!("{legacy}{HANDOFF_HEADER_CANONICAL}: v1.bad.bad\r\n"),
            "/bad-token",
        )
        .await;
        let mut tampered = valid_token.clone().into_bytes();
        let last = tampered.last_mut().unwrap();
        *last = if *last == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(tampered).unwrap();
        let _tampered = raw_connect_request(
            proxy.addr,
            upstream,
            &format!("{legacy}{HANDOFF_HEADER_CANONICAL}: {tampered}\r\n"),
            "/tampered",
        )
        .await;
        let other_signer =
            HandoffSigner::generate_instance_lifetime("other-instance", 1, "other-net").unwrap();
        let wrong_key = other_signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();
        let _wrong_key = raw_connect_request(
            proxy.addr,
            upstream,
            &format!("{legacy}{HANDOFF_HEADER_CANONICAL}: {wrong_key}\r\n"),
            "/wrong-key",
        )
        .await;
        // Ordinary loopback plain-HTTP request with spoofed legacy metadata.
        let mut plain = TcpStream::connect(proxy.addr).await.unwrap();
        let plain_request = format!(
            "GET http://{upstream}/plain-forged HTTP/1.1\r\nHost: {upstream}\r\n{legacy}Connection: close\r\n\r\n"
        );
        plain.write_all(plain_request.as_bytes()).await.unwrap();
        assert!(read_response(&mut plain).await.contains("200 OK"));
        let rows = proxy.wait_rows(5).await;
        for path in [
            "/legacy",
            "/bad-token",
            "/tampered",
            "/wrong-key",
            "/plain-forged",
        ] {
            let row = rows.iter().find(|row| row.path == path).unwrap();
            assert_eq!(row.source_type, "local_proxy", "path={path}");
            assert_eq!(row.client_ip.as_deref(), Some("127.0.0.1"), "path={path}");
            assert_eq!(row.identity_source, "unknown", "path={path}");
            assert_eq!(row.confidence, "unknown", "path={path}");
            assert_eq!(row.device_id, None, "path={path}");
        }
    }

    #[tokio::test]
    async fn wireguard_in_memory_handoff_confirms_transport_identity_without_headers() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("wg-memory").await;
        let verified = proxy.issue_verified(HandoffPeer::wireguard_peer(
            "wg-peer-public-key",
            "10.7.0.9".parse().unwrap(),
            Some("WG Phone".into()),
        ));
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = probe.local_addr().unwrap();
        drop(probe);
        proxy
            .state
            .handoff
            .register_in_memory(local.to_string(), verified)
            .unwrap();
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.set_reuseaddr(true).unwrap();
        socket.bind(local).unwrap();
        let mut stream = socket.connect(proxy.addr).await.unwrap();
        stream
            .write_all(
                format!("CONNECT {upstream} HTTP/1.1\r\nHost: {upstream}\r\n\r\n").as_bytes(),
            )
            .await
            .unwrap();
        assert!(read_headers(&mut stream).await.starts_with("HTTP/1.1 200"));
        stream
            .write_all(b"GET /wg-memory HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        assert!(read_response(&mut stream).await.contains("200 OK"));
        let rows = proxy.wait_rows(1).await;
        let row = rows.iter().find(|row| row.path == "/wg-memory").unwrap();
        assert_eq!(row.source_type, "gateway");
        assert_eq!(row.client_ip.as_deref(), Some("10.7.0.9"));
        assert_eq!(row.identity_source, "wireguard_peer");
        assert_eq!(row.confidence, "confirmed");
        let device_id = row
            .device_id
            .clone()
            .expect("confirmed WireGuard device registered");
        let device = proxy
            .store
            .device_registry()
            .get_device(&device_id)
            .unwrap()
            .expect("confirmed registry row exists");
        assert_eq!(device.confidence, "confirmed");
        assert_eq!(device.identity_source, "wireguard_peer");
        assert_eq!(device.public_key.as_deref(), Some("wg-peer-public-key"));
        assert_eq!(device.tunnel_addr, Some("10.7.0.9".parse().unwrap()));
        assert_eq!(proxy.state.handoff.in_memory_len(), 0);
    }

    #[tokio::test]
    async fn two_wireguard_peers_same_host_stay_distinct_and_revoked_peer_is_demoted() {
        let upstream = spawn_upstream().await;
        let proxy = TestProxy::start("wg-registry-multi").await;
        let verified_a = proxy.issue_verified(HandoffPeer::wireguard_peer(
            "wg-multi-a",
            "10.7.0.11".parse().unwrap(),
            Some("WG A".into()),
        ));
        let verified_b = proxy.issue_verified(HandoffPeer::wireguard_peer(
            "wg-multi-b",
            "10.7.0.12".parse().unwrap(),
            Some("WG B".into()),
        ));
        let local_a = reserve_loopback();
        let local_b = reserve_loopback();
        proxy
            .state
            .handoff
            .register_in_memory(local_a.to_string(), verified_a.clone())
            .unwrap();
        proxy
            .state
            .handoff
            .register_in_memory(local_b.to_string(), verified_b.clone())
            .unwrap();
        let (response_a, response_b) = tokio::join!(
            local_connect_get(proxy.addr, local_a, upstream, "/same-host-a"),
            local_connect_get(proxy.addr, local_b, upstream, "/same-host-b")
        );
        assert!(response_a.contains("/same-host-a"));
        assert!(response_b.contains("/same-host-b"));
        let rows = proxy.wait_rows(2).await;
        let row_a = rows.iter().find(|row| row.path == "/same-host-a").unwrap();
        let row_b = rows.iter().find(|row| row.path == "/same-host-b").unwrap();
        let device_a = row_a.device_id.clone().expect("peer A has a device");
        let device_b = row_b.device_id.clone().expect("peer B has a device");
        assert_ne!(device_a, device_b);
        let registry = proxy.store.device_registry();
        let record_a = registry.get_device(&device_a).unwrap().unwrap();
        let record_b = registry.get_device(&device_b).unwrap().unwrap();
        assert_eq!(record_a.public_key.as_deref(), Some("wg-multi-a"));
        assert_eq!(record_b.public_key.as_deref(), Some("wg-multi-b"));
        assert_eq!(record_a.tunnel_addr, Some("10.7.0.11".parse().unwrap()));
        assert_eq!(record_b.tunnel_addr, Some("10.7.0.12".parse().unwrap()));
        for row in [row_a, row_b] {
            assert_eq!(row.host, upstream.ip().to_string());
            assert_eq!(row.source_type, "gateway");
            assert_eq!(row.identity_source, "wireguard_peer");
            assert_eq!(row.confidence, "confirmed");
        }

        registry.revoke_device(&device_a).unwrap();
        let local_revoked = reserve_loopback();
        proxy
            .state
            .handoff
            .register_in_memory(local_revoked.to_string(), verified_a)
            .unwrap();
        let local_b_again = reserve_loopback();
        proxy
            .state
            .handoff
            .register_in_memory(local_b_again.to_string(), verified_b)
            .unwrap();
        let (revoked_response, b_response) = tokio::join!(
            local_connect_get(proxy.addr, local_revoked, upstream, "/revoked-a"),
            local_connect_get(proxy.addr, local_b_again, upstream, "/same-host-b-again")
        );
        assert!(revoked_response.contains("/revoked-a"));
        assert!(b_response.contains("/same-host-b-again"));
        let rows = proxy.wait_rows(4).await;
        let revoked = rows.iter().find(|row| row.path == "/revoked-a").unwrap();
        assert_eq!(revoked.source_type, "gateway");
        assert_eq!(revoked.client_ip, None);
        assert_eq!(revoked.identity_source, "unknown");
        assert_eq!(revoked.confidence, "unknown");
        assert_eq!(revoked.device_id, None);
        let b_again = rows
            .iter()
            .find(|row| row.path == "/same-host-b-again")
            .unwrap();
        assert_eq!(b_again.device_id.as_deref(), Some(device_b.as_str()));
        assert_eq!(b_again.identity_source, "wireguard_peer");
        assert_eq!(b_again.confidence, "confirmed");
    }

    #[test]
    fn direct_typed_handoff_constructor_sets_gateway_context_without_headers() {
        let path = temp_store_path("direct-handoff");
        let store = Arc::new(Store::open(&path).unwrap());
        let (events, _) = broadcast::channel::<String>(8);
        let state = Arc::new(CaptureState {
            store,
            events,
            rules: Arc::new(RwLock::new(Rules::default())),
            passthrough: Arc::new(RwLock::new(Vec::new())),
            handoff: HandoffRuntime::ephemeral(),
        });
        let signer =
            HandoffSigner::generate_instance_lifetime("direct-instance", 1, "direct-net").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let verified = signer
            .issue_verified(
                HandoffPeer::wireguard_peer("direct-wg-key", "10.7.0.10".parse().unwrap(), None),
                now,
            )
            .unwrap();
        let handler = CaptureHandler::with_verified_handoff(state, verified);
        assert_eq!(handler.connection.source_type.as_deref(), Some("gateway"));
        let identity = handler.connection.identity.as_ref().unwrap();
        assert_eq!(identity.client_ip, "10.7.0.10");
        assert_eq!(identity.identity_source, "wireguard_peer");
        assert_eq!(identity.confidence, "confirmed");
        assert!(identity.device_id.is_some());
        let _ = std::fs::remove_file(&path);
    }
}
