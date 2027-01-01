//! Capture handler: turns hudsucker HTTP exchanges and WebSocket frames into
//! persisted records and live engine events.
//!
//! This module lives in the UI-free engine runtime. It depends only on the
//! engine command API through [`CaptureSink`] and on the adapter-provided
//! [`HandoffProvider`]; it never imports axum/Web UI or Lite types.

use super::handoff::{HandoffProvider, NoHandoff, HANDOFF_HEADER};
use super::transparent::is_valid_sni_hostname;
use crate::device_registry::{ObservedPeer, PeerObservation, VerifiedPeer};
use crate::rules::Rules;
use crate::store::{Captured, WsFrameInput};
use crate::Engine;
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
use proxybot_core::{CoreError, DeviceResolution, RequestSummary, MAX_BODY_BYTES};
use std::io::Read;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, RwLock};

/// Engine-facing capture persistence operations, implemented by `Engine` and
/// by the Lite `Store` adapter (which dereferences the same engine).
pub trait CaptureSink: Send + Sync {
    fn record_request(&self, captured: &Captured) -> Result<RequestSummary, CoreError>;
    fn record_ws_frame(&self, frame: &WsFrameInput) -> Result<(), CoreError>;
    fn record_tls_attempt(
        &self,
        ts_ms: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<(), CoreError>;
    fn update_response_body(
        &self,
        id: i64,
        bytes: &[u8],
        truncated: bool,
        headers: &[(String, String)],
    ) -> Result<(), CoreError>;
    fn observe_observation(
        &self,
        observation: &PeerObservation,
        now_ms: i64,
    ) -> Result<DeviceResolution, CoreError>;
}

impl CaptureSink for Engine {
    fn record_request(&self, captured: &Captured) -> Result<RequestSummary, CoreError> {
        Engine::record_request(self, captured)
    }

    fn record_ws_frame(&self, frame: &WsFrameInput) -> Result<(), CoreError> {
        Engine::record_ws_frame(self, frame)
    }

    fn record_tls_attempt(
        &self,
        ts_ms: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<(), CoreError> {
        Engine::record_tls_attempt(self, ts_ms, host, client_ip, passthrough)
    }

    fn update_response_body(
        &self,
        id: i64,
        bytes: &[u8],
        truncated: bool,
        headers: &[(String, String)],
    ) -> Result<(), CoreError> {
        Engine::update_response_body(self, id, bytes, truncated, headers)
    }

    fn observe_observation(
        &self,
        observation: &PeerObservation,
        now_ms: i64,
    ) -> Result<DeviceResolution, CoreError> {
        Engine::observe_verified(self, observation, now_ms)
    }
}

/// Observable capture identity resolved for a connection. Exposed read-only on
/// [`CaptureHandler`] for diagnostics/regression tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionIdentity {
    pub client_ip: String,
    pub connection_id: String,
    pub identity_source: String,
    pub confidence: String,
    pub device_id: Option<String>,
}

pub struct CaptureState<H: HandoffProvider = NoHandoff> {
    /// Persistence sink (engine handle or Lite `Store` adapter).
    pub store: Arc<dyn CaptureSink>,
    pub rules: Arc<RwLock<Rules>>,
    /// Host suffixes that are forwarded without TLS interception (pinned apps).
    pub passthrough: Arc<RwLock<Vec<String>>>,
    /// Adapter-provided authenticated gateway handoff verifier / in-memory
    /// registry. An engine-only runtime uses [`NoHandoff`].
    pub handoff: H,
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
    identity: Option<ConnectionIdentity>,
}

pub struct CaptureHandler<H: HandoffProvider = NoHandoff> {
    state: Arc<CaptureState<H>>,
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

impl<H: HandoffProvider> Clone for CaptureHandler<H> {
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

impl<H: HandoffProvider> CaptureHandler<H> {
    pub fn new(state: Arc<CaptureState<H>>) -> Self {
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
    /// `CaptureState::handoff` in-memory registration.
    #[allow(dead_code)]
    pub fn with_verified_handoff(state: Arc<CaptureState<H>>, verified: H::Verified) -> Self {
        let identity = resolve_verified_identity(&state, &verified, "in-memory-handoff");
        let connection = ConnectionMetadata {
            source_type: Some(state.handoff.source_type().into()),
            identity,
            ..ConnectionMetadata::default()
        };
        Self {
            state,
            pending: None,
            connection,
        }
    }

    /// Source type established by a verified handoff for this connection, if any.
    pub fn connection_source_type(&self) -> Option<&str> {
        self.connection.source_type.as_deref()
    }

    /// Identity resolved for this connection, if a verified handoff supplied one.
    pub fn connection_identity(&self) -> Option<&ConnectionIdentity> {
        self.connection.identity.as_ref()
    }
}

fn identity_from_observation(
    observation: &PeerObservation,
    connection_id: &str,
) -> Option<ConnectionIdentity> {
    // Unknown has neither address; TUN carries a source IP and WireGuard
    // carries a tunnel address, so the typed context maps without ambiguity.
    let client_ip = match &observation.peer {
        ObservedPeer::TunSourceIp { client_ip, .. } => *client_ip,
        ObservedPeer::WireGuardPeer { tunnel_addr, .. } => *tunnel_addr,
        ObservedPeer::Unknown => return None,
    };
    Some(ConnectionIdentity {
        client_ip: client_ip.to_string(),
        connection_id: connection_id.to_string(),
        identity_source: observation.identity_source.as_str().into(),
        confidence: observation.confidence.as_str().into(),
        device_id: None,
    })
}

/// Resolve the typed handoff into a registry device without ever guessing from
/// source IP reuse, host, port or time. Revoked devices are deliberately
/// demoted to unknown capture identity (no device_id, no confirmed marker).
fn resolve_verified_identity<H: HandoffProvider>(
    state: &Arc<CaptureState<H>>,
    verified: &H::Verified,
    connection_id: &str,
) -> Option<ConnectionIdentity> {
    let observation = verified.observation();
    let mut identity = identity_from_observation(&observation, connection_id)?;
    match state.store.observe_observation(&observation, now_ms()) {
        Ok(DeviceResolution::Active(device)) => {
            identity.device_id = Some(device.device_id);
        }
        Ok(DeviceResolution::Revoked(_)) => return None,
        Ok(DeviceResolution::Unknown) => {}
        Err(error) => {
            tracing::warn!(%error, "device registry observation failed; leaving request unregistered");
        }
    }
    Some(identity)
}

impl<H: HandoffProvider> HttpHandler for CaptureHandler<H> {
    fn should_intercept_tls(
        &mut self,
        ctx: &HttpContext,
        client_hello: hudsucker::rustls::server::ClientHello<'_>,
    ) -> impl std::future::Future<Output = bool> + Send {
        let state = self.state.clone();
        let host = client_hello
            .server_name()
            .map(str::to_string)
            .filter(|host| is_valid_sni_hostname(host));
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
                    .record_tls_attempt(now_ms(), &host, Some(&client_ip), passthrough)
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
                .and_then(|token| state.handoff.verify_provider_token(token, now_ms()).ok())
                .or_else(|| {
                    state
                        .handoff
                        .take_provider_in_memory(&ctx.client_addr.to_string(), now_ms())
                });
            if let Some(verified) = verified {
                // Verified gateway provenance only. CONNECT establishes the
                // shared tunnel identity for subsequent tunneled requests.
                // A transport-confirmed WireGuard peer is also safe for
                // plain HTTP/80 because every stream is keyed by the
                // authenticated handshake; TUN/sing-box HTTP/80 handed to us
                // as gateway/unknown stays unknown.
                let observation = verified.observation();
                self.connection.source_type = Some(state.handoff.source_type().into());
                if is_connect || matches!(observation.peer, ObservedPeer::WireGuardPeer { .. }) {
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
                    if let Ok(scheme) = "https".parse() {
                        parts.scheme = Some(scheme);
                    }
                    if let Ok(authority) = format!("{sni}:{port}").parse::<Authority>() {
                        parts.authority = Some(authority);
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
                    if let Ok(scheme) = scheme.parse() {
                        parts.scheme = Some(scheme);
                        parts.authority = Some(authority);
                        if let Ok(uri) = Uri::from_parts(parts) {
                            *req.uri_mut() = uri;
                        }
                    }
                }
            }

            let (host, path, scheme) = request_target(&req);
            let (app, metadata_only) = {
                let rules = state.rules.read().await;
                (rules.classify(&host), rules.metadata_only())
            };
            let (head, body) = req.into_parts();
            let (body, mut captured, mut truncated, mut req_body_state) = if metadata_only {
                // Metadata-only capture: never buffer, decode or persist the
                // request body. Forward the original stream and headers
                // untouched. `unavailable` is the honest state when the
                // client declared (or may have sent) a body that the user
                // chose not to store; `none` stays `none`.
                let body_state = if request_body_may_exist(&head.headers, head.version) {
                    "unavailable"
                } else {
                    "none"
                };
                (body, None, false, body_state)
            } else {
                match capture_body(body, &head.headers, head.version).await {
                    Ok(captured_body) => captured_body,
                    Err(error) => {
                        // Never forward an empty body with the original
                        // Content-Length/Transfer-Encoding headers. The client
                        // gets a clean gateway error and the upstream sees no
                        // malformed request.
                        tracing::warn!(
                            %error,
                            "failed to buffer request body; rejecting request"
                        );
                        let response = Response::builder()
                            .status(hudsucker::hyper::StatusCode::BAD_GATEWAY)
                            .body(Body::from("request body capture failed"))
                            .unwrap_or_else(|_| Response::new(Body::empty()));
                        return RequestOrResponse::Response(response);
                    }
                }
            };
            let mut headers = headers;
            if let Some(bytes) = captured.as_mut() {
                if let Some(encoding) = content_encoding(&head.headers) {
                    if let Some((decoded, decode_truncated)) = decode_content(bytes, &encoding) {
                        *bytes = decoded;
                        if decode_truncated {
                            truncated = true;
                            req_body_state = "truncated";
                        }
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
            let metadata_only = state.rules.read().await.metadata_only();
            let (parts, body) = res.into_parts();
            let response_encoding = content_encoding(&parts.headers);

            // Tee every response body: forward bytes unchanged while buffering up
            // to MAX_BODY_BYTES for the inspector. This covers chunked responses
            // and unknown lengths without breaking large downloads. The one-shot
            // completion channel is bounded (capacity 1), matching the single
            // final BodyCapture message TeeBody can send. In metadata-only
            // mode the body is forwarded untouched and nothing is buffered.
            let (res, mut body_rx) = if metadata_only {
                (Response::from_parts(parts, body), None)
            } else {
                let (tx, rx) = mpsc::channel::<BodyCapture>(1);
                let tee = TeeBody::new(body, MAX_BODY_BYTES, tx);
                (
                    Response::from_parts(parts, Body::from(tee.boxed())),
                    Some(rx),
                )
            };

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
            match state.store.record_request(&captured) {
                Ok(summary) => {
                    if let Some(mut rx) = body_rx.take() {
                        let store = state.store.clone();
                        let mut headers = stored_resp_headers.clone();
                        tokio::spawn(async move {
                            if let Some(capture) = rx.recv().await {
                                let mut bytes = capture.bytes;
                                let mut truncated = capture.truncated;
                                if let Some(encoding) = response_encoding.as_deref() {
                                    if let Some((decoded, decode_truncated)) =
                                        decode_content(&bytes, encoding)
                                    {
                                        bytes = decoded;
                                        truncated |= decode_truncated;
                                        headers.push((
                                            "x-proxybot-decoded-from".into(),
                                            encoding.to_string(),
                                        ));
                                    }
                                }
                                if let Err(error) = store
                                    .update_response_body(summary.id, &bytes, truncated, &headers)
                                {
                                    tracing::warn!(%error, "failed to persist response body");
                                }
                            }
                        });
                    }
                }
                Err(error) => tracing::warn!(%error, "failed to persist captured request"),
            }

            res
        }
    }
}

impl<H: HandoffProvider> WebSocketHandler for CaptureHandler<H> {
    fn handle_message(
        &mut self,
        ctx: &WebSocketContext,
        message: Message,
    ) -> impl std::future::Future<Output = Option<Message>> + Send {
        let state = self.state.clone();
        let meta = ws_meta(ctx);
        let (opcode, size, encoding, mut payload, mut truncated) = ws_payload(&message);

        async move {
            // Metadata-only: keep frame metadata (opcode, size, direction)
            // but never persist the payload content.
            if state.rules.read().await.metadata_only() {
                payload.clear();
                truncated = false;
            }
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
                if let Err(error) = state.store.record_ws_frame(&frame) {
                    tracing::warn!(%error, "failed to persist WebSocket frame");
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
    sink: Option<mpsc::Sender<BodyCapture>>,
}

impl TeeBody {
    fn new(inner: Body, cap: usize, sink: mpsc::Sender<BodyCapture>) -> Self {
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
            let _ = sink.try_send(BodyCapture {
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
) -> Result<(Body, Option<Vec<u8>>, bool, &'static str), String> {
    let length = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    let body_may_exist = request_body_may_exist(headers, version);
    if !body_may_exist {
        return Ok((body, None, false, "none"));
    }
    let should_capture = matches!(length, Some(len) if len > 0 && len <= MAX_BODY_BYTES);
    if !should_capture {
        // The request declares a body (or may carry one over HTTP/2) but this
        // capture path cannot prove it has all of it. Refuse to let the UI
        // copy a command that silently drops the body.
        return Ok((body, None, true, "unavailable"));
    }

    match body.collect().await {
        Ok(collected) => {
            let bytes: Bytes = collected.to_bytes();
            let truncated = bytes.len() > MAX_BODY_BYTES;
            let body_bytes = bytes.slice(..bytes.len().min(MAX_BODY_BYTES));
            Ok((
                Body::from(Full::new(body_bytes.clone())),
                Some(body_bytes.to_vec()),
                truncated,
                if truncated { "truncated" } else { "complete" },
            ))
        }
        Err(error) => Err(error.to_string()),
    }
}

/// True when the request declares (or may carry) a message body. For
/// HTTP/1.x, no Content-Length and no Transfer-Encoding means there is no
/// body. HTTP/2 can carry DATA without either header, so its body presence is
/// treated as unknown rather than claiming "no body".
fn request_body_may_exist(headers: &hudsucker::hyper::HeaderMap, version: Version) -> bool {
    let length = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    let has_content_length = headers.contains_key(CONTENT_LENGTH);
    let has_transfer_encoding = headers.contains_key(TRANSFER_ENCODING);
    match length {
        Some(0) => false,
        Some(_) => true,
        None if has_content_length || has_transfer_encoding => true,
        None => {
            version != Version::HTTP_11
                && version != Version::HTTP_10
                && version != Version::HTTP_09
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

const DECODE_LIMIT: usize = 4 * 1024 * 1024;

fn decode_content(bytes: &[u8], encoding: &str) -> Option<(Vec<u8>, bool)> {
    fn read_limited<R: Read>(mut reader: R) -> Option<(Vec<u8>, bool)> {
        let mut output = Vec::new();
        reader
            .by_ref()
            .take(DECODE_LIMIT as u64 + 1)
            .read_to_end(&mut output)
            .ok()?;
        let truncated = output.len() > DECODE_LIMIT;
        output.truncate(DECODE_LIMIT);
        Some((output, truncated))
    }

    match encoding {
        "gzip" | "x-gzip" => read_limited(flate2::read::GzDecoder::new(bytes)),
        "deflate" => read_limited(flate2::read::ZlibDecoder::new(bytes)),
        "br" => read_limited(brotli::Decompressor::new(bytes, 4096)),
        _ => None,
    }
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

    #[tokio::test]
    async fn capture_body_collect_error_returns_err_instead_of_empty_body() {
        use hudsucker::futures::stream;
        let body_stream = stream::once(async {
            Err::<Bytes, std::io::Error>(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "injected body read failure",
            ))
        });
        let body = Body::from_stream(body_stream);
        let mut headers = hudsucker::hyper::HeaderMap::new();
        headers.insert(
            CONTENT_LENGTH,
            hudsucker::hyper::header::HeaderValue::from_static("4"),
        );
        let result = capture_body(body, &headers, Version::HTTP_11).await;
        assert!(
            result.is_err(),
            "body collect errors must be returned, not replaced by an empty body"
        );
    }

    #[test]
    fn decode_content_marks_the_4_mib_cap_as_truncated() {
        use flate2::write::GzEncoder;
        use flate2::Compression;
        use std::io::Write as _;

        let original = vec![b'a'; DECODE_LIMIT + 128];
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&original).unwrap();
        let compressed = encoder.finish().unwrap();
        let (decoded, truncated) = decode_content(&compressed, "gzip").unwrap();
        assert!(truncated);
        assert_eq!(decoded.len(), DECODE_LIMIT);

        let small = b"hello".repeat(3);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&small).unwrap();
        let compressed = encoder.finish().unwrap();
        let (decoded, truncated) = decode_content(&compressed, "gzip").unwrap();
        assert!(!truncated);
        assert_eq!(decoded, small);
    }

    #[test]
    fn request_body_presence_detection_matches_http_semantics() {
        let mut headers = hudsucker::hyper::HeaderMap::new();
        assert!(!request_body_may_exist(&headers, Version::HTTP_11));
        headers.insert(
            CONTENT_LENGTH,
            hudsucker::hyper::header::HeaderValue::from_static("0"),
        );
        assert!(!request_body_may_exist(&headers, Version::HTTP_11));
        headers.insert(
            CONTENT_LENGTH,
            hudsucker::hyper::header::HeaderValue::from_static("5"),
        );
        assert!(request_body_may_exist(&headers, Version::HTTP_11));
        // HTTP/2 may carry DATA without Content-Length/Transfer-Encoding.
        assert!(request_body_may_exist(
            &hudsucker::hyper::HeaderMap::new(),
            Version::HTTP_2
        ));
    }

    /// End-to-end proof that the runtime-only `Rules::set_metadata_only`
    /// switch (set by the Desktop "only metadata" rule preset) is honored by
    /// the real capture handler: traffic is forwarded normally, but request
    /// and response bodies are not persisted while the switch is on, and are
    /// persisted again (default behavior) after turning it off on the same
    /// shared `Rules` value. WebSocket payload suppression is covered by the
    /// metadata-only branch in `WebSocketHandler::handle_message`.
    #[tokio::test]
    async fn metadata_only_rule_switch_does_not_persist_bodies_but_forwards_traffic() {
        use crate::runtime::handoff::NoHandoff;
        use crate::runtime::server::{CaptureRuntime, EngineControl, RuntimeConfig};
        use proxybot_core::{ListFilter, Query, QueryResponse};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::{TcpListener, TcpStream};

        async fn spawn_upstream() -> std::net::SocketAddr {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move {
                loop {
                    let Ok((mut stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let mut request = Vec::new();
                        let mut chunk = [0_u8; 2048];
                        // Read until the request body arrives (Content-Length: 12).
                        loop {
                            let n = match tokio::time::timeout(
                                std::time::Duration::from_secs(2),
                                stream.read(&mut chunk),
                            )
                            .await
                            {
                                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                                Ok(Ok(n)) => n,
                            };
                            request.extend_from_slice(&chunk[..n]);
                            if let Some(pos) =
                                request.windows(4).position(|window| window == b"\r\n\r\n")
                            {
                                if request.len() >= pos + 4 + 12 {
                                    break;
                                }
                            }
                        }
                        let body = "upstream-ok-body";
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

        async fn proxy_post(
            proxy: std::net::SocketAddr,
            upstream: std::net::SocketAddr,
            path: &str,
        ) -> String {
            let mut stream = TcpStream::connect(proxy).await.unwrap();
            let request = format!(
                "POST http://{upstream}{path} HTTP/1.1\r\nHost: {upstream}\r\nContent-Type: text/plain\r\nContent-Length: 12\r\nConnection: close\r\n\r\nrequest-body"
            );
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = Vec::new();
            let mut chunk = [0_u8; 2048];
            loop {
                match tokio::time::timeout(
                    std::time::Duration::from_millis(500),
                    stream.read(&mut chunk),
                )
                .await
                {
                    Ok(Ok(0)) | Err(_) => break,
                    Ok(Ok(n)) => response.extend_from_slice(&chunk[..n]),
                    Ok(Err(_)) => break,
                }
            }
            String::from_utf8_lossy(&response).into_owned()
        }

        async fn wait_row(engine: &crate::Engine, path: &str) -> proxybot_core::RequestSummary {
            for _ in 0..400 {
                if let Ok(QueryResponse::Requests(page)) = engine.query(Query::ListRequests {
                    filter: ListFilter::default(),
                    limit: 200,
                    cursor: None,
                }) {
                    if let Some(row) = page.items.into_iter().find(|row| row.path == path) {
                        return row;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("request path {path} was not captured");
        }

        fn detail(engine: &crate::Engine, id: i64) -> proxybot_core::RequestDetail {
            match engine.query(Query::RequestDetail { id }) {
                Ok(QueryResponse::Request(Some(detail))) => detail,
                _ => panic!("request detail {id} missing"),
            }
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "proxybot-engine-metadata-capture-{}-{nanos}",
            std::process::id()
        ));
        let db_path = base.with_extension("sqlite");
        let ca_dir = base.with_extension("ca");
        let upstream = spawn_upstream().await;
        let engine = Arc::new(crate::Engine::open(&db_path).unwrap());
        let sink: Arc<dyn CaptureSink> = engine.clone();
        let control: Arc<dyn EngineControl> = engine.clone();
        let mut initial_rules = Rules::default();
        initial_rules.set_metadata_only(true);
        let rules = Arc::new(RwLock::new(initial_rules));
        let config = RuntimeConfig::new(
            ([127, 0, 0, 1], 0).into(),
            ([127, 0, 0, 1], 0).into(),
            ([127, 0, 0, 1], 0).into(),
            &ca_dir,
            sink,
            control,
            rules.clone(),
            Arc::new(RwLock::new(Vec::<String>::new())),
            NoHandoff,
        )
        .with_join_timeout(std::time::Duration::from_secs(2));
        let mut runtime = CaptureRuntime::start(config).await.unwrap();
        let proxy = runtime.proxy_addr();

        // 1. Metadata-only: bodies are forwarded but never stored.
        let response = proxy_post(proxy, upstream, "/meta").await;
        assert!(
            response.contains("upstream-ok-body"),
            "response body must still be forwarded: {response}"
        );
        let meta_row = wait_row(&engine, "/meta").await;
        assert_eq!(meta_row.status, Some(200));
        // Give any stray background persistence a moment to (not) land.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let meta_detail = detail(&engine, meta_row.id);
        assert!(
            meta_detail.req_body.is_none(),
            "metadata-only must not persist the request body"
        );
        assert!(
            meta_detail.resp_body.is_none(),
            "metadata-only must not persist the response body"
        );
        assert_eq!(meta_detail.req_body_state, "unavailable");
        // Headers remain metadata and are still stored.
        assert!(meta_detail
            .resp_headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type")));

        // 2. Flip the shared runtime setting off: default behavior restores
        //    body persistence for subsequent requests without a restart.
        rules.write().await.set_metadata_only(false);
        let response = proxy_post(proxy, upstream, "/full").await;
        assert!(response.contains("upstream-ok-body"));
        let full_row = wait_row(&engine, "/full").await;
        let mut full_detail = detail(&engine, full_row.id);
        for _ in 0..200 {
            full_detail = detail(&engine, full_row.id);
            if full_detail.resp_body.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(full_detail.req_body_state, "complete");
        assert_eq!(
            full_detail.req_body.as_ref().map(|body| body.text.as_str()),
            Some("request-body")
        );
        assert_eq!(
            full_detail
                .resp_body
                .as_ref()
                .map(|body| body.text.as_str()),
            Some("upstream-ok-body")
        );

        runtime.shutdown().await.unwrap();
        let _ = engine.shutdown();
        let _ = engine.join();
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }
        let _ = std::fs::remove_dir_all(&ca_dir);
    }
}
