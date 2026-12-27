//! Transparent interception adapter.
//!
//! `pf` redirects device :80/:443 traffic to this listener. The adapter peeks at
//! the first bytes, discovers the destination host from TLS SNI or the HTTP Host
//! header, then hands the connection to the explicit MITM proxy on localhost by
//! synthesizing a CONNECT / absolute-form request. This keeps the mature
//! hudsucker MITM engine as the single interception implementation.

use super::handoff::{HandoffProvider, HANDOFF_HEADER_CANONICAL};
use crate::device_registry::{ObservedPeer, VerifiedPeer};
use anyhow::{Context, Result};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// Maximum bytes peeked/buffered for transparent protocol detection and headers.
pub const MAX_PEEK: usize = 16 * 1024;
const MAX_TRANSPARENT_CONNECTIONS: usize = 256;
const WIREGUARD_PREAMBLE: &str = "PBWG1 ";
const WIREGUARD_PREAMBLE_MAGIC: &[u8] = b"PBWG1";

/// Validate a TLS SNI server name before it is used in a synthesized CONNECT,
/// Host header, or log line. TLS SNI carries an ASCII DNS host name (IDNs are
/// represented by their `xn--` punycode form); IP literals, CR/LF, spaces,
/// control characters and malformed DNS labels are rejected.
pub fn is_valid_sni_hostname(name: &str) -> bool {
    if name.is_empty() || name.len() > 253 || !name.is_ascii() {
        return false;
    }
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    name.split('.').all(|label| {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if bytes[0] == b'-' || bytes[bytes.len() - 1] == b'-' {
            return false;
        }
        bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    })
}

/// Default time allowed to receive the first protocol bytes on a new
/// connection. Covers idle clients and slow partial prefixes that never reach
/// the five-byte protocol discriminator.
pub(crate) const DEFAULT_FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(10);
/// Total time allowed to receive/validate the bounded WireGuard preamble line.
pub(crate) const DEFAULT_PREAMBLE_TIMEOUT: Duration = Duration::from_secs(5);
/// Total time allowed to receive complete plain HTTP request headers after the
/// method prefix is detected. Request-body streaming/keepalive after headers
/// are complete is not bound by this timeout.
pub(crate) const DEFAULT_HTTP_HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// Total time allowed to receive a complete TLS record (ClientHello) after its
/// five-byte record header has been peeked.
pub(crate) const DEFAULT_TLS_RECORD_TIMEOUT: Duration = Duration::from_secs(10);
/// Time allowed for the local proxy connect/CONNECT handshake before entering
/// an unbounded bidirectional stream.
pub(crate) const DEFAULT_PROXY_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeoutPhase {
    FirstByte,
    Preamble,
    HttpHeader,
    TlsRecord,
    ProxyHandshake,
}

#[derive(Debug, Default)]
pub struct TransparentStats {
    accepted_total: AtomicU64,
    limit_rejected_total: AtomicU64,
    active_connections: AtomicUsize,
    peak_active_connections: AtomicUsize,
    finished_total: AtomicU64,
    timeouts_first_byte: AtomicU64,
    timeouts_preamble: AtomicU64,
    timeouts_http_header: AtomicU64,
    timeouts_tls_record: AtomicU64,
    timeouts_proxy_handshake: AtomicU64,
    protocol_rejected_total: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct TransparentStatsSnapshot {
    pub accepted_total: u64,
    pub limit_rejected_total: u64,
    pub active_connections: usize,
    pub peak_active_connections: usize,
    pub finished_total: u64,
    pub timeouts_first_byte: u64,
    pub timeouts_preamble: u64,
    pub timeouts_http_header: u64,
    pub timeouts_tls_record: u64,
    pub timeouts_proxy_handshake: u64,
    pub protocol_rejected_total: u64,
}

impl TransparentStats {
    pub fn snapshot(&self) -> TransparentStatsSnapshot {
        TransparentStatsSnapshot {
            accepted_total: self.accepted_total.load(Ordering::Relaxed),
            limit_rejected_total: self.limit_rejected_total.load(Ordering::Relaxed),
            active_connections: self.active_connections.load(Ordering::Relaxed),
            peak_active_connections: self.peak_active_connections.load(Ordering::Relaxed),
            finished_total: self.finished_total.load(Ordering::Relaxed),
            timeouts_first_byte: self.timeouts_first_byte.load(Ordering::Relaxed),
            timeouts_preamble: self.timeouts_preamble.load(Ordering::Relaxed),
            timeouts_http_header: self.timeouts_http_header.load(Ordering::Relaxed),
            timeouts_tls_record: self.timeouts_tls_record.load(Ordering::Relaxed),
            timeouts_proxy_handshake: self.timeouts_proxy_handshake.load(Ordering::Relaxed),
            protocol_rejected_total: self.protocol_rejected_total.load(Ordering::Relaxed),
        }
    }

    fn record_timeout(&self, phase: TimeoutPhase) {
        match phase {
            TimeoutPhase::FirstByte => &self.timeouts_first_byte,
            TimeoutPhase::Preamble => &self.timeouts_preamble,
            TimeoutPhase::HttpHeader => &self.timeouts_http_header,
            TimeoutPhase::TlsRecord => &self.timeouts_tls_record,
            TimeoutPhase::ProxyHandshake => &self.timeouts_proxy_handshake,
        }
        .fetch_add(1, Ordering::Relaxed);
    }

    fn protocol_rejected(&self) {
        self.protocol_rejected_total.fetch_add(1, Ordering::Relaxed);
    }

    fn connection_entered(&self) {
        let active = self.active_connections.fetch_add(1, Ordering::Relaxed) + 1;
        let mut peak = self.peak_active_connections.load(Ordering::Relaxed);
        while active > peak {
            match self.peak_active_connections.compare_exchange_weak(
                peak,
                active,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(observed) => peak = observed,
            }
        }
    }

    fn connection_finished(&self) {
        self.finished_total.fetch_add(1, Ordering::Relaxed);
        self.active_connections.fetch_sub(1, Ordering::Relaxed);
    }
}

/// RAII guard so every spawned task releases its concurrency slot and updates
/// counters even if it returns early, is cancelled, or unwinds.
struct ConnectionGuard {
    stats: Arc<TransparentStats>,
}

impl ConnectionGuard {
    fn enter(stats: Arc<TransparentStats>) -> Self {
        stats.connection_entered();
        Self { stats }
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.stats.connection_finished();
    }
}

#[derive(Debug, Clone)]
pub struct TransparentConfig {
    pub max_connections: usize,
    pub first_byte_timeout: Duration,
    pub preamble_timeout: Duration,
    pub http_header_timeout: Duration,
    pub tls_record_timeout: Duration,
    pub proxy_handshake_timeout: Duration,
    pub stats: Arc<TransparentStats>,
}

impl Default for TransparentConfig {
    fn default() -> Self {
        Self {
            max_connections: MAX_TRANSPARENT_CONNECTIONS,
            first_byte_timeout: DEFAULT_FIRST_BYTE_TIMEOUT,
            preamble_timeout: DEFAULT_PREAMBLE_TIMEOUT,
            http_header_timeout: DEFAULT_HTTP_HEADER_TIMEOUT,
            tls_record_timeout: DEFAULT_TLS_RECORD_TIMEOUT,
            proxy_handshake_timeout: DEFAULT_PROXY_HANDSHAKE_TIMEOUT,
            stats: Arc::new(TransparentStats::default()),
        }
    }
}

pub async fn serve<H: HandoffProvider>(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<H>,
) -> Result<()> {
    serve_with_tls_port(listen, proxy, handoff, 443).await
}

/// Same transparent adapter with an explicit CONNECT port for the TLS branch.
/// Production always uses `serve` (443); tests use this to run an offline local
/// HTTPS upstream without binding privileged port 443.
pub async fn serve_with_tls_port<H: HandoffProvider>(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<H>,
    tls_port: u16,
) -> Result<()> {
    serve_with_config(
        listen,
        proxy,
        handoff,
        tls_port,
        TransparentConfig::default(),
    )
    .await
}

pub(crate) async fn serve_with_config<H: HandoffProvider>(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<H>,
    tls_port: u16,
    config: TransparentConfig,
) -> Result<()> {
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind transparent listener on {listen}"))?;
    serve_on_listener(listener, proxy, handoff, tls_port, config).await
}

/// Serve on an already-bound listener without an external shutdown signal.
/// Used by Gateway/WireGuard relay callers and Lite tests; the returned future
/// runs until the listener/task is aborted.
pub async fn serve_on_listener<H: HandoffProvider>(
    listener: TcpListener,
    proxy: SocketAddr,
    handoff: Option<H>,
    tls_port: u16,
    config: TransparentConfig,
) -> Result<()> {
    serve_on_listener_inner(listener, proxy, handoff, tls_port, config, None).await
}

/// Serve on a pre-bound listener until `shutdown` becomes true, then stop
/// accepting, abort in-flight adapter tasks and release the listener port.
/// Used by [`super::server::CaptureRuntime`].
pub async fn serve_on_listener_with_shutdown<H: HandoffProvider>(
    listener: TcpListener,
    proxy: SocketAddr,
    handoff: Option<H>,
    tls_port: u16,
    config: TransparentConfig,
    shutdown: watch::Receiver<bool>,
) -> Result<()> {
    serve_on_listener_inner(listener, proxy, handoff, tls_port, config, Some(shutdown)).await
}

async fn serve_on_listener_inner<H: HandoffProvider>(
    listener: TcpListener,
    proxy: SocketAddr,
    handoff: Option<H>,
    tls_port: u16,
    config: TransparentConfig,
    mut shutdown: Option<watch::Receiver<bool>>,
) -> Result<()> {
    let listen = listener.local_addr()?;
    tracing::info!(%listen, %proxy, "transparent adapter listening");
    let limiter = Arc::new(tokio::sync::Semaphore::new(config.max_connections));
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        while tasks.try_join_next().is_some() {}
        let accepted = match shutdown.as_mut() {
            Some(rx) => {
                if *rx.borrow() {
                    break;
                }
                tokio::select! {
                    changed = rx.changed() => {
                        if changed.is_err() || *rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    accepted = listener.accept() => accepted,
                }
            }
            None => listener.accept().await,
        };
        let (stream, peer) = match accepted {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "transparent accept failed");
                continue;
            }
        };
        config.stats.accepted_total.fetch_add(1, Ordering::Relaxed);
        let Ok(permit) = limiter.clone().try_acquire_owned() else {
            config
                .stats
                .limit_rejected_total
                .fetch_add(1, Ordering::Relaxed);
            let snapshot = config.stats.snapshot();
            tracing::warn!(
                %peer,
                accepted = snapshot.accepted_total,
                limit_rejected = snapshot.limit_rejected_total,
                active = snapshot.active_connections,
                "transparent connection limit reached; dropping client"
            );
            drop(stream);
            continue;
        };
        let handoff = handoff.clone();
        let config = config.clone();
        let guard = ConnectionGuard::enter(config.stats.clone());
        tasks.spawn(async move {
            let _permit = permit;
            let _guard = guard;
            if let Err(error) = handle(stream, proxy, handoff.as_ref(), tls_port, &config).await {
                tracing::debug!(%peer, %error, "transparent connection closed");
            }
        });
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    Ok(())
}

async fn bounded<T, Fut>(
    duration: Duration,
    phase: TimeoutPhase,
    stats: &TransparentStats,
    future: Fut,
) -> io::Result<T>
where
    Fut: Future<Output = io::Result<T>>,
{
    match tokio::time::timeout(duration, future).await {
        Ok(result) => result,
        Err(_) => {
            stats.record_timeout(phase);
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("transparent {phase:?} timeout"),
            ))
        }
    }
}

async fn peek_initial(client: &mut TcpStream, head: &mut [u8; MAX_PEEK]) -> io::Result<usize> {
    let mut peeked = 0;
    while peeked < 5 {
        let n = client.peek(&mut head[peeked..]).await?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "client closed before protocol bytes",
            ));
        }
        peeked += n;
    }
    Ok(peeked)
}

async fn read_preamble_line(client: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        client.read_exact(&mut byte).await?;
        if byte[0] == b'\n' {
            return Ok(Some(line));
        }
        if byte[0] != b'\r' {
            line.push(byte[0]);
        }
        if line.len() > 8 * 1024 {
            return Ok(None);
        }
    }
}

async fn handle<H: HandoffProvider>(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&H>,
    tls_port: u16,
    config: &TransparentConfig,
) -> io::Result<()> {
    let stats = &config.stats;
    let mut head = [0_u8; MAX_PEEK];
    let peeked = bounded(
        config.first_byte_timeout,
        TimeoutPhase::FirstByte,
        stats,
        peek_initial(&mut client, &mut head),
    )
    .await?;

    let mut peer_token: Option<String> = None;
    if &head[..5] == WIREGUARD_PREAMBLE_MAGIC {
        // Native WireGuard handoff: consume exactly one bounded preamble line
        // carrying an HMAC-authenticated, typed peer token. The preamble has a
        // bounded read deadline, but authentication/rejection rules are
        // unchanged: a forged preamble is rejected and never falls back.
        let Some(line) = bounded(
            config.preamble_timeout,
            TimeoutPhase::Preamble,
            stats,
            read_preamble_line(&mut client),
        )
        .await?
        else {
            stats.protocol_rejected();
            return Ok(());
        };
        let Ok(line_text) = std::str::from_utf8(&line) else {
            stats.protocol_rejected();
            return Ok(());
        };
        let Some(token) = line_text.strip_prefix(WIREGUARD_PREAMBLE) else {
            stats.protocol_rejected();
            return Ok(());
        };
        let Some(runtime) = handoff else {
            stats.protocol_rejected();
            tracing::warn!("WireGuard handoff token received without a configured verifier");
            return Ok(());
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        let Ok(verified) = runtime.verify_provider_token(token, now_ms) else {
            stats.protocol_rejected();
            tracing::debug!("rejected unauthenticated WireGuard handoff preamble");
            return Ok(());
        };
        if !matches!(
            verified.observation().peer,
            ObservedPeer::WireGuardPeer { .. }
        ) {
            stats.protocol_rejected();
            tracing::debug!("rejected non-WireGuard token in WireGuard preamble");
            return Ok(());
        }
        peer_token = Some(token.to_string());
        head = [0_u8; MAX_PEEK];
        let peeked_after_preamble = bounded(
            config.first_byte_timeout,
            TimeoutPhase::FirstByte,
            stats,
            peek_initial(&mut client, &mut head),
        )
        .await?;
        if peeked_after_preamble < 5 {
            stats.protocol_rejected();
            return Ok(());
        }
    }

    if head[0] == 0x16 && head[1] == 0x03 {
        let record_len = u16::from_be_bytes([head[3], head[4]]) as usize + 5;
        if record_len > MAX_PEEK {
            stats.protocol_rejected();
            return Ok(());
        }
        // peek did not consume; read exactly the ClientHello record under a
        // bounded deadline so a partial TLS record cannot hold a slot forever.
        let mut hello = vec![0_u8; record_len];
        bounded(
            config.tls_record_timeout,
            TimeoutPhase::TlsRecord,
            stats,
            client.read_exact(&mut hello),
        )
        .await?;
        let Some(sni) = parse_sni(&hello) else {
            stats.protocol_rejected();
            tracing::debug!("TLS connection without SNI; skipping");
            return Ok(());
        };
        return tls_via_proxy(
            client,
            proxy,
            &sni,
            &hello,
            peer_token.as_deref(),
            tls_port,
            config,
        )
        .await;
    }

    if looks_like_http(&head[..peeked.min(head.len())]) {
        return http_via_proxy(client, proxy, handoff, peer_token.as_deref(), config).await;
    }

    stats.protocol_rejected();
    Ok(())
}

async fn tls_via_proxy(
    mut client: TcpStream,
    proxy: SocketAddr,
    sni: &str,
    hello: &[u8],
    peer_token: Option<&str>,
    tls_port: u16,
    config: &TransparentConfig,
) -> io::Result<()> {
    let stats = &config.stats;
    let mut upstream = bounded(
        config.proxy_handshake_timeout,
        TimeoutPhase::ProxyHandshake,
        stats,
        TcpStream::connect(proxy),
    )
    .await?;
    let mut connect = format!(
        "CONNECT {sni}:{tls_port} HTTP/1.1\r\nHost: {sni}:{tls_port}\r\nProxy-Connection: keep-alive\r\n"
    );
    if let Some(token) = peer_token {
        connect.push_str(&format!("{HANDOFF_HEADER_CANONICAL}: {token}\r\n"));
    }
    connect.push_str("\r\n");
    let accepted = bounded(
        config.proxy_handshake_timeout,
        TimeoutPhase::ProxyHandshake,
        stats,
        async {
            upstream.write_all(connect.as_bytes()).await?;
            let mut response = Vec::new();
            if !read_until_headers(&mut upstream, &mut response).await? {
                return Ok(false);
            }
            if !response.starts_with(b"HTTP/1.1 200") && !response.starts_with(b"HTTP/1.0 200") {
                tracing::debug!(sni, "proxy refused CONNECT");
                return Ok(false);
            }
            upstream.write_all(hello).await?;
            Ok(true)
        },
    )
    .await?;
    if !accepted {
        return Ok(());
    }
    // Long-lived TLS tunnel: no idle timeout once the CONNECT handshake and
    // ClientHello forwarding are complete.
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

async fn http_via_proxy<H: HandoffProvider>(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&H>,
    peer_token: Option<&str>,
    config: &TransparentConfig,
) -> io::Result<()> {
    let stats = &config.stats;
    let buffer = bounded(
        config.http_header_timeout,
        TimeoutPhase::HttpHeader,
        stats,
        async {
            let mut buffer = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let n = client.read(&mut chunk).await?;
                if n == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "client closed before HTTP headers were complete",
                    ));
                }
                buffer.extend_from_slice(&chunk[..n]);
                if find_header_end(&buffer).is_some() {
                    return Ok(buffer);
                }
                if buffer.len() > MAX_PEEK {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "HTTP headers exceed MAX_PEEK",
                    ));
                }
            }
        },
    )
    .await?;
    let Some(header_end) = find_header_end(&buffer) else {
        stats.protocol_rejected();
        return Ok(());
    };
    let head = &buffer[..header_end];
    let rest = &buffer[header_end..];
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Ok(());
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Ok(());
    };
    let host = find_header(&text, "host");
    let Some(host) = host else {
        return Ok(());
    };
    let absolute = if target.starts_with("http://") || target.starts_with("https://") {
        target.to_string()
    } else {
        format!("http://{host}{target}")
    };

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    let rewritten = rewrite_http_head(
        method, &absolute, version, &text, handoff, now_ms, peer_token,
    );

    let mut upstream = bounded(
        config.proxy_handshake_timeout,
        TimeoutPhase::ProxyHandshake,
        stats,
        TcpStream::connect(proxy),
    )
    .await?;
    bounded(
        config.proxy_handshake_timeout,
        TimeoutPhase::ProxyHandshake,
        stats,
        async {
            upstream.write_all(rewritten.as_bytes()).await?;
            if !rest.is_empty() {
                upstream.write_all(rest).await?;
            }
            Ok(())
        },
    )
    .await?;
    // Once headers are complete, request-body uploads and long-lived keepalive
    // tunnels are streamed without a bootstrap idle timeout.
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

pub fn rewrite_http_head<H: HandoffProvider>(
    method: &str,
    absolute: &str,
    version: &str,
    text: &str,
    handoff: Option<&H>,
    now_ms: i64,
    peer_token: Option<&str>,
) -> String {
    let mut rewritten = String::new();
    rewritten.push_str(&format!("{method} {absolute} {version}\r\n"));
    // Strip every client-supplied X-ProxyBot-* header. Only a signed handoff
    // token generated by this proxy's gateway key file may carry provenance.
    for line in text.split("\r\n").skip(1) {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("connection:")
            || lower.starts_with("proxy-connection:")
            || lower.starts_with("x-proxybot-")
        {
            continue;
        }
        rewritten.push_str(line);
        rewritten.push_str("\r\n");
    }
    if let Some(token) = peer_token {
        rewritten.push_str(&format!("{HANDOFF_HEADER_CANONICAL}: {token}\r\n"));
    } else if let Some(runtime) = handoff {
        match runtime.sign_unknown_provider_token(now_ms) {
            Ok(token) => {
                rewritten.push_str(&format!("{HANDOFF_HEADER_CANONICAL}: {token}\r\n"));
            }
            Err(error) => {
                tracing::debug!(%error, "gateway handoff unavailable for transparent HTTP");
            }
        }
    }
    rewritten.push_str("Connection: close\r\n\r\n");
    rewritten
}

async fn read_until_headers(stream: &mut TcpStream, buffer: &mut Vec<u8>) -> io::Result<bool> {
    let mut chunk = [0_u8; 1024];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(false);
        }
        buffer.extend_from_slice(&chunk[..n]);
        if find_header_end(buffer).is_some() {
            return Ok(true);
        }
        if buffer.len() > MAX_PEEK {
            return Ok(false);
        }
    }
}

/// Return the end offset (after `\r\n\r\n`) of an HTTP header block.
pub fn find_header_end(buffer: &[u8]) -> Option<usize> {
    buffer
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

fn looks_like_http(bytes: &[u8]) -> bool {
    const METHODS: [&[u8]; 7] = [
        b"GET ",
        b"POST ",
        b"PUT ",
        b"HEAD ",
        b"DELETE ",
        b"OPTIONS ",
        b"PATCH ",
    ];
    METHODS.iter().any(|method| bytes.starts_with(method))
}

fn find_header(text: &str, name: &str) -> Option<String> {
    let prefix = format!("{}:", name.to_ascii_lowercase());
    text.lines()
        .find(|line| line.to_ascii_lowercase().starts_with(&prefix))
        .map(|line| line[prefix.len()..].trim().to_string())
}

/// Minimal TLS ClientHello SNI parser (RFC 6066). Returns None for no SNI.
pub fn parse_sni(record: &[u8]) -> Option<String> {
    if record.len() < 5 + 4 {
        return None;
    }
    if record[0] != 0x16 || record[1] != 0x03 {
        return None;
    }
    let mut cursor = 5; // skip TLS record header
    if *record.get(cursor)? != 0x01 {
        return None; // ClientHello
    }
    cursor += 4; // handshake header
    cursor += 2 + 32; // version + random
    let session_len = *record.get(cursor)? as usize;
    cursor += 1 + session_len;
    let cipher_len = u16::from_be_bytes([*record.get(cursor)?, *record.get(cursor + 1)?]) as usize;
    cursor += 2 + cipher_len;
    let compression_len = *record.get(cursor)? as usize;
    cursor += 1 + compression_len;
    if cursor + 2 > record.len() {
        return None;
    }
    let extensions_len = u16::from_be_bytes([record[cursor], record[cursor + 1]]) as usize;
    cursor += 2;
    let extensions_end = (cursor + extensions_len).min(record.len());
    while cursor + 4 <= extensions_end {
        let kind = u16::from_be_bytes([record[cursor], record[cursor + 1]]);
        let len = u16::from_be_bytes([record[cursor + 2], record[cursor + 3]]) as usize;
        cursor += 4;
        if kind == 0x0000 {
            // server_name extension
            let data = record.get(cursor..cursor + len)?;
            if data.len() < 5 {
                return None;
            }
            let name_len = u16::from_be_bytes([data[3], data[4]]) as usize;
            let name = data.get(5..5 + name_len)?;
            let name = String::from_utf8(name.to_vec()).ok()?;
            return is_valid_sni_hostname(&name).then_some(name);
        }
        cursor += len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_http_methods() {
        assert!(looks_like_http(b"GET / HTTP/1.1\r\n"));
        assert!(looks_like_http(b"POST /x HTTP/1.1\r\n"));
        assert!(!looks_like_http(b"\x16\x03\x01"));
    }

    #[test]
    fn finds_header_end() {
        assert_eq!(
            find_header_end(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(27)
        );
    }

    #[test]
    fn sni_hostname_validation_accepts_dns_and_punycode_only() {
        for good in [
            "example.com",
            "sub.EXAMPLE.com.",
            "xn--bcher-kva.example",
            "localhost",
        ] {
            assert!(is_valid_sni_hostname(good), "expected valid SNI: {good:?}");
        }
        let long_label = format!("{}.example", "a".repeat(64));
        let long_name = format!("{}.example", "a".repeat(250));
        for bad in [
            "",
            "bad host",
            "evil\r\nX-ProxyBot-Handoff: forged",
            "evil\u{0000}.com",
            "a..b",
            "-bad.example",
            "bad-.example",
            "example.com:443",
            "127.0.0.1",
            "éxample.com",
            long_label.as_str(),
            long_name.as_str(),
        ] {
            assert!(!is_valid_sni_hostname(bad), "expected invalid SNI: {bad:?}");
        }
    }
}
