//! Transparent interception adapter.
//!
//! `pf` redirects device :80/:443 traffic to this listener. The adapter peeks at
//! the first bytes, discovers the destination host from TLS SNI or the HTTP Host
//! header, then hands the connection to the explicit MITM proxy on localhost by
//! synthesizing a CONNECT / absolute-form request. This keeps the mature
//! hudsucker MITM engine as the single interception implementation.

use crate::gateway_handoff::{HandoffPeer, HandoffRuntime, HANDOFF_HEADER_CANONICAL};
use anyhow::{Context, Result};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MAX_PEEK: usize = 16 * 1024;
const MAX_TRANSPARENT_CONNECTIONS: usize = 256;
const WIREGUARD_PREAMBLE: &str = "PBWG1 ";
const WIREGUARD_PREAMBLE_MAGIC: &[u8] = b"PBWG1";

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
pub(crate) struct TransparentConfig {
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

pub async fn serve(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
) -> Result<()> {
    serve_with_tls_port(listen, proxy, handoff, 443).await
}

/// Same transparent adapter with an explicit CONNECT port for the TLS branch.
/// Production always uses `serve` (443); tests use this to run an offline local
/// HTTPS upstream without binding privileged port 443.
pub async fn serve_with_tls_port(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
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

pub(crate) async fn serve_with_config(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
    tls_port: u16,
    config: TransparentConfig,
) -> Result<()> {
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind transparent listener on {listen}"))?;
    serve_on_listener(listener, proxy, handoff, tls_port, config).await
}

pub(crate) async fn serve_on_listener(
    listener: TcpListener,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
    tls_port: u16,
    config: TransparentConfig,
) -> Result<()> {
    let listen = listener.local_addr()?;
    tracing::info!(%listen, %proxy, "transparent adapter listening");
    let limiter = Arc::new(tokio::sync::Semaphore::new(config.max_connections));
    loop {
        let (stream, peer) = match listener.accept().await {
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
        tokio::spawn(async move {
            let _permit = permit;
            let _guard = guard;
            if let Err(error) = handle(stream, proxy, handoff.as_ref(), tls_port, &config).await {
                tracing::debug!(%peer, %error, "transparent connection closed");
            }
        });
    }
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

async fn handle(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&HandoffRuntime>,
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
        let Ok(verified) = runtime.verify_token(token, now_ms) else {
            stats.protocol_rejected();
            tracing::debug!("rejected unauthenticated WireGuard handoff preamble");
            return Ok(());
        };
        if !matches!(verified.peer(), HandoffPeer::WireGuardPeer { .. }) {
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

async fn http_via_proxy(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&HandoffRuntime>,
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

fn rewrite_http_head(
    method: &str,
    absolute: &str,
    version: &str,
    text: &str,
    handoff: Option<&HandoffRuntime>,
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
        match runtime.sign_gateway_unknown_token(now_ms) {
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

fn find_header_end(buffer: &[u8]) -> Option<usize> {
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
pub(crate) fn parse_sni(record: &[u8]) -> Option<String> {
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
            return String::from_utf8(name.to_vec()).ok();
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

    #[tokio::test]
    async fn wireguard_preamble_requires_verified_wireguard_peer_token() {
        use crate::gateway_handoff::{HandoffPeer, HandoffSigner, HandoffVerifier};
        use std::time::Instant;
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::time::{timeout, Duration};

        let dir = std::env::temp_dir().join(format!(
            "proxybot-preamble-security-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("handoff.json");
        let signer =
            HandoffSigner::generate_instance_lifetime("preamble-test", 1, "test-net").unwrap();
        signer.write_key_file(&key_file, None).unwrap();
        let runtime = HandoffRuntime::with_key_file(&key_file);
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let listen_addr = reserved.local_addr().unwrap();
        drop(reserved);
        let server_runtime = runtime.clone();
        let server_task = tokio::spawn(async move {
            let _ = serve(listen_addr, proxy_addr, Some(server_runtime)).await;
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match TcpStream::connect(listen_addr).await {
                Ok(probe) => {
                    drop(probe);
                    break;
                }
                Err(_) if Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                Err(error) => panic!("transparent server did not start: {error}"),
            }
        }

        // Forged token: the preamble is rejected and no upstream connection is made.
        let mut forged = TcpStream::connect(listen_addr).await.unwrap();
        forged
            .write_all(
                b"PBWG1 v1.forged.bad\r\nGET http://example.test/ HTTP/1.1\r\nHost: example.test\r\n\r\n",
            )
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(200), proxy_listener.accept())
                .await
                .is_err(),
            "forged preamble must not reach the proxy"
        );

        // A valid token for a different transport kind is not a WireGuard peer.
        let tun_token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.10".parse().unwrap(),
                None,
            ))
            .unwrap();
        let mut wrong_transport = TcpStream::connect(listen_addr).await.unwrap();
        wrong_transport
            .write_all(
                format!(
                    "PBWG1 {tun_token}\r\nGET http://example.test/ HTTP/1.1\r\nHost: example.test\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        assert!(
            timeout(Duration::from_millis(200), proxy_listener.accept())
                .await
                .is_err(),
            "non-WireGuard token must not pass the WireGuard preamble"
        );

        // A valid WireGuard peer token is forwarded exactly once and raw client
        // spoofed provenance headers remain stripped.
        let wireguard_token = signer
            .sign(HandoffPeer::wireguard_peer(
                "wg-preamble-public-key",
                "10.7.0.21".parse().unwrap(),
                Some("WG preamble".into()),
            ))
            .unwrap();
        let mut client = TcpStream::connect(listen_addr).await.unwrap();
        client
            .write_all(
                format!(
                    "PBWG1 {wireguard_token}\r\nGET http://example.test/wg HTTP/1.1\r\nHost: example.test\r\nX-ProxyBot-Source: forged\r\nX-ProxyBot-Confidence: confirmed\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (mut upstream, _) = timeout(Duration::from_secs(2), proxy_listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let length = timeout(Duration::from_secs(2), upstream.read(&mut chunk))
                .await
                .unwrap()
                .unwrap();
            assert!(length > 0);
            request.extend_from_slice(&chunk[..length]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        let text = String::from_utf8_lossy(&request);
        assert!(!text.to_ascii_lowercase().contains("x-proxybot-source"));
        assert_eq!(
            text.to_ascii_lowercase()
                .matches("x-proxybot-handoff:")
                .count(),
            1
        );
        assert!(text.contains(&format!("X-ProxyBot-Handoff: {wireguard_token}\r\n")));
        upstream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await
            .unwrap();
        let mut reply = Vec::new();
        let _ = timeout(Duration::from_secs(2), client.read_to_end(&mut reply)).await;
        assert!(String::from_utf8_lossy(&reply).contains("200 OK"));
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let verified = HandoffVerifier::new(&key_file)
            .verify_token(&wireguard_token, now)
            .unwrap();
        assert!(matches!(
            verified.peer(),
            HandoffPeer::WireGuardPeer { transport_peer_id, tunnel_addr, .. }
                if transport_peer_id == "wg-preamble-public-key"
                    && *tunnel_addr == "10.7.0.21".parse::<std::net::IpAddr>().unwrap()
        ));
        server_task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_rewrite_strips_spoofed_headers_and_attaches_signed_handoff() {
        use crate::gateway_handoff::{
            HandoffPeer, HandoffSigner, HandoffVerifier, HANDOFF_HEADER_CANONICAL,
        };
        let dir = std::env::temp_dir().join(format!(
            "proxybot-transparent-handoff-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("handoff.json");
        let signer =
            HandoffSigner::generate_instance_lifetime("transparent-test", 1, "test-net").unwrap();
        signer.write_key_file(&key_file, None).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let text = "GET http://example.test/ HTTP/1.1\r\nHost: example.test\r\nX-ProxyBot-Handoff: forged\r\nX-ProxyBot-Source: gateway\r\nX-ProxyBot-Client-IP: 192.168.3.190\r\nX-ProxyBot-Confidence: confirmed\r\nConnection: keep-alive\r\n\r\n";
        let runtime = HandoffRuntime::with_key_file(&key_file);
        let rewritten = rewrite_http_head(
            "GET",
            "http://example.test/",
            "HTTP/1.1",
            text,
            Some(&runtime),
            now,
            None,
        );
        assert!(!rewritten.contains("forged"));
        assert!(!rewritten.to_ascii_lowercase().contains("x-proxybot-source"));
        assert!(!rewritten
            .to_ascii_lowercase()
            .contains("x-proxybot-client-ip"));
        assert_eq!(
            rewritten
                .to_ascii_lowercase()
                .matches("x-proxybot-handoff:")
                .count(),
            1
        );
        let token = rewritten
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{HANDOFF_HEADER_CANONICAL}: ")))
            .unwrap();
        let verified = HandoffVerifier::new(&key_file)
            .verify_token(token, now)
            .unwrap();
        assert_eq!(verified.peer(), &HandoffPeer::Unknown);
        assert_eq!(
            verified.peer_context().identity,
            crate::gateway_handoff::PeerIdentity::Unknown
        );
        assert_eq!(verified.client_ip(), None);

        let missing = dir.join("missing.json");
        let missing_runtime = HandoffRuntime::with_key_file(&missing);
        let rewritten = rewrite_http_head(
            "GET",
            "http://example.test/",
            "HTTP/1.1",
            text,
            Some(&missing_runtime),
            now,
            None,
        );
        assert!(!rewritten.to_ascii_lowercase().contains("x-proxybot-"));
        assert!(rewritten.contains("Host: example.test"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn timeout_config(max_connections: usize) -> TransparentConfig {
        TransparentConfig {
            max_connections,
            first_byte_timeout: Duration::from_millis(120),
            preamble_timeout: Duration::from_millis(120),
            http_header_timeout: Duration::from_millis(120),
            tls_record_timeout: Duration::from_millis(120),
            proxy_handshake_timeout: Duration::from_millis(800),
            stats: Arc::new(TransparentStats::default()),
        }
    }

    async fn wait_for_stats<F>(
        stats: &Arc<TransparentStats>,
        predicate: F,
        timeout: Duration,
        label: &str,
    ) -> TransparentStatsSnapshot
    where
        F: Fn(&TransparentStatsSnapshot) -> bool,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let snapshot = stats.snapshot();
            if predicate(&snapshot) {
                return snapshot;
            }
            if tokio::time::Instant::now() >= deadline {
                panic!("timed out waiting for {label}; stats={snapshot:?}");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn spawn_adapter(
        proxy: SocketAddr,
        config: TransparentConfig,
    ) -> (SocketAddr, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let _ = serve_on_listener(listener, proxy, None, 443, config).await;
        });
        (addr, task)
    }

    async fn read_until_contains(stream: &mut TcpStream, needle: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 2048];
        let read = async {
            loop {
                let n = stream.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.windows(needle.len()).any(|window| window == needle) {
                    break;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(3), read)
            .await
            .expect("timed out waiting for response bytes");
        bytes
    }

    async fn read_proxy_request(
        stream: &mut TcpStream,
        pending: &mut Vec<u8>,
    ) -> io::Result<(String, Vec<u8>)> {
        loop {
            if let Some(end) = find_header_end(pending) {
                let head = String::from_utf8_lossy(&pending[..end]).to_string();
                let content_length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let total = end + content_length;
                while pending.len() < total {
                    let mut chunk = [0u8; 4096];
                    let n = stream.read(&mut chunk).await?;
                    if n == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "proxy closed before request body",
                        ));
                    }
                    pending.extend_from_slice(&chunk[..n]);
                }
                let body = pending[end..total].to_vec();
                pending.drain(..total);
                return Ok((head, body));
            }
            let mut chunk = [0u8; 4096];
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "proxy closed before request headers",
                ));
            }
            pending.extend_from_slice(&chunk[..n]);
            if pending.len() > MAX_PEEK {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "proxy request headers exceed MAX_PEEK",
                ));
            }
        }
    }

    async fn respond_http(stream: &mut TcpStream, body: &str) {
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    }

    fn tls_client_hello(sni: &str) -> Vec<u8> {
        let name = sni.as_bytes();
        let mut sni_data = Vec::new();
        sni_data.extend_from_slice(&((name.len() + 3) as u16).to_be_bytes());
        sni_data.push(0);
        sni_data.extend_from_slice(&(name.len() as u16).to_be_bytes());
        sni_data.extend_from_slice(name);
        let mut extensions = Vec::new();
        extensions.extend_from_slice(&0u16.to_be_bytes());
        extensions.extend_from_slice(&(sni_data.len() as u16).to_be_bytes());
        extensions.extend_from_slice(&sni_data);

        let mut handshake = Vec::new();
        handshake.push(0x01);
        handshake.extend_from_slice(&[0, 0, 0]);
        handshake.extend_from_slice(&[0x03, 0x03]);
        handshake.extend_from_slice(&[0u8; 32]);
        handshake.push(0);
        handshake.extend_from_slice(&2u16.to_be_bytes());
        handshake.extend_from_slice(&[0x13, 0x01]);
        handshake.push(1);
        handshake.push(0);
        handshake.extend_from_slice(&(extensions.len() as u16).to_be_bytes());
        handshake.extend_from_slice(&extensions);
        let body_len = (handshake.len() - 4) as u32;
        handshake[1..4].copy_from_slice(&body_len.to_be_bytes()[1..]);
        assert_eq!(
            parse_sni(&{
                let mut record = vec![0x16, 0x03, 0x01];
                record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
                record.extend_from_slice(&handshake);
                record
            }),
            Some(sni.to_string())
        );
        let mut record = vec![0x16, 0x03, 0x01];
        record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
        record.extend_from_slice(&handshake);
        record
    }

    #[tokio::test]
    async fn slow_first_byte_connections_time_out_release_slots_and_count_limit() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(3);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let mut slow_clients = Vec::new();
        for _ in 0..3 {
            slow_clients.push(TcpStream::connect(addr).await.unwrap());
        }
        wait_for_stats(
            &stats,
            |snapshot| snapshot.active_connections == 3,
            Duration::from_secs(2),
            "all slow clients occupying slots",
        )
        .await;

        let mut rejected = TcpStream::connect(addr).await.unwrap();
        let mut byte = [0u8; 1];
        let rejected_read = tokio::time::timeout(Duration::from_secs(2), rejected.read(&mut byte))
            .await
            .expect("rejected client read timed out");
        assert!(
            matches!(rejected_read, Ok(0) | Err(_)),
            "limit rejection must close the socket"
        );
        let full = wait_for_stats(
            &stats,
            |snapshot| snapshot.limit_rejected_total == 1,
            Duration::from_secs(2),
            "limit rejection counter",
        )
        .await;
        assert_eq!(full.active_connections, 3);
        assert_eq!(full.peak_active_connections, 3);

        let released = wait_for_stats(
            &stats,
            |snapshot| snapshot.timeouts_first_byte == 3 && snapshot.active_connections == 0,
            Duration::from_secs(3),
            "slow first-byte timeouts releasing all slots",
        )
        .await;
        assert_eq!(released.finished_total, 3);
        assert_eq!(released.limit_rejected_total, 1);
        assert_eq!(released.accepted_total, 4);
        assert_eq!(released.peak_active_connections, 3);
        assert_eq!(released.protocol_rejected_total, 0);

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (head, _) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head.starts_with("GET http://example.test/after-timeout HTTP/1.1"));
            respond_http(&mut upstream, "after-timeout-ok").await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(
                b"GET http://example.test/after-timeout HTTP/1.1\r\nHost: example.test\r\n\r\n",
            )
            .await
            .unwrap();
        let response = read_until_contains(&mut client, b"after-timeout-ok").await;
        assert!(String::from_utf8_lossy(&response).contains("after-timeout-ok"));
        proxy_task.await.unwrap();
        drop(client);
        let finished = wait_for_stats(
            &stats,
            |snapshot| snapshot.finished_total == 4 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "normal connection task cleanup",
        )
        .await;
        assert_eq!(finished.accepted_total, 5);
        assert_eq!(finished.limit_rejected_total, 1);
        assert_eq!(finished.timeouts_first_byte, 3);
        assert_eq!(finished.peak_active_connections, 3);
        drop(slow_clients);
        server.abort();
    }

    #[tokio::test]
    async fn partial_http_header_times_out_then_slot_is_reusable() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(1);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let mut partial = TcpStream::connect(addr).await.unwrap();
        partial
            .write_all(b"GET /partial HTTP/1.1\r\nHost: example.test\r\n")
            .await
            .unwrap();
        let timed_out = wait_for_stats(
            &stats,
            |snapshot| snapshot.timeouts_http_header == 1 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "partial HTTP header timeout",
        )
        .await;
        assert_eq!(timed_out.finished_total, 1);
        assert_eq!(timed_out.timeouts_first_byte, 0);
        assert_eq!(timed_out.peak_active_connections, 1);
        drop(partial);

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (head, _) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head.starts_with("GET http://example.test/after-http-timeout HTTP/1.1"));
            respond_http(&mut upstream, "http-recovered").await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET http://example.test/after-http-timeout HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .await
            .unwrap();
        let response = read_until_contains(&mut client, b"http-recovered").await;
        assert!(String::from_utf8_lossy(&response).contains("http-recovered"));
        proxy_task.await.unwrap();
        drop(client);
        let final_stats = wait_for_stats(
            &stats,
            |snapshot| snapshot.finished_total == 2 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "HTTP timeout slot cleanup",
        )
        .await;
        assert_eq!(final_stats.timeouts_http_header, 1);
        assert_eq!(final_stats.accepted_total, 2);
        server.abort();
    }

    #[tokio::test]
    async fn partial_tls_record_times_out_then_slot_is_reusable() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(1);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let mut partial = TcpStream::connect(addr).await.unwrap();
        // TLS handshake record header announces 64 bytes, but only 10 arrive.
        partial
            .write_all(&[0x16, 0x03, 0x01, 0x00, 0x40, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10])
            .await
            .unwrap();
        let timed_out = wait_for_stats(
            &stats,
            |snapshot| snapshot.timeouts_tls_record == 1 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "partial TLS record timeout",
        )
        .await;
        assert_eq!(timed_out.finished_total, 1);
        assert_eq!(timed_out.timeouts_first_byte, 0);
        drop(partial);

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (head, _) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head.starts_with("GET http://example.test/after-tls-timeout HTTP/1.1"));
            respond_http(&mut upstream, "tls-recovered").await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(
                b"GET http://example.test/after-tls-timeout HTTP/1.1\r\nHost: example.test\r\n\r\n",
            )
            .await
            .unwrap();
        let response = read_until_contains(&mut client, b"tls-recovered").await;
        assert!(String::from_utf8_lossy(&response).contains("tls-recovered"));
        proxy_task.await.unwrap();
        drop(client);
        let final_stats = wait_for_stats(
            &stats,
            |snapshot| snapshot.finished_total == 2 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "TLS timeout slot cleanup",
        )
        .await;
        assert_eq!(final_stats.timeouts_tls_record, 1);
        assert_eq!(final_stats.timeouts_http_header, 0);
        server.abort();
    }

    #[tokio::test]
    async fn partial_wireguard_preamble_times_out_without_weakening_authentication() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(1);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let mut partial = TcpStream::connect(addr).await.unwrap();
        partial.write_all(b"PBWG1 ").await.unwrap();
        let timed_out = wait_for_stats(
            &stats,
            |snapshot| snapshot.timeouts_preamble == 1 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "partial WireGuard preamble timeout",
        )
        .await;
        assert_eq!(timed_out.finished_total, 1);
        assert_eq!(timed_out.timeouts_first_byte, 0);
        drop(partial);

        // A forged preamble still never reaches the proxy, and the slot is
        // reusable for an ordinary HTTP request after the timeout.
        let mut forged = TcpStream::connect(addr).await.unwrap();
        forged
            .write_all(b"PBWG1 v1.forged.bad\r\nGET http://example.test/ HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(150), proxy_listener.accept())
                .await
                .is_err(),
            "forged preamble must never reach the proxy"
        );
        drop(forged);
        let after_forged = wait_for_stats(
            &stats,
            |snapshot| snapshot.active_connections == 0 && snapshot.protocol_rejected_total == 1,
            Duration::from_secs(2),
            "forged preamble cleanup",
        )
        .await;
        assert_eq!(after_forged.timeouts_preamble, 1);

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (head, _) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head.starts_with("GET http://example.test/after-preamble-timeout HTTP/1.1"));
            respond_http(&mut upstream, "preamble-recovered").await;
        });
        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(b"GET http://example.test/after-preamble-timeout HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .await
            .unwrap();
        let response = read_until_contains(&mut client, b"preamble-recovered").await;
        assert!(String::from_utf8_lossy(&response).contains("preamble-recovered"));
        proxy_task.await.unwrap();
        drop(client);
        wait_for_stats(
            &stats,
            |snapshot| snapshot.finished_total == 3 && snapshot.active_connections == 0,
            Duration::from_secs(2),
            "preamble recovery cleanup",
        )
        .await;
        server.abort();
    }

    #[tokio::test]
    async fn slow_upload_and_keepalive_after_headers_are_not_killed() {
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(1);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            let (head1, body1) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head1.starts_with("POST http://example.test/slow-upload HTTP/1.1"));
            assert_eq!(body1, b"hello");
            respond_http(&mut upstream, "first-ok").await;

            let (head2, body2) = read_proxy_request(&mut upstream, &mut pending)
                .await
                .unwrap();
            assert!(head2.starts_with("GET http://example.test/keepalive HTTP/1.1"));
            assert!(body2.is_empty());
            respond_http(&mut upstream, "second-ok").await;
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        client
            .write_all(
                b"POST /slow-upload HTTP/1.1\r\nHost: example.test\r\nContent-Length: 5\r\n\r\n",
            )
            .await
            .unwrap();
        // Delay the request body past the header/first-byte deadlines: this is
        // a normal slow upload after the header phase, not slowloris.
        tokio::time::sleep(Duration::from_millis(280)).await;
        client.write_all(b"hello").await.unwrap();
        let first = read_until_contains(&mut client, b"first-ok").await;
        assert!(String::from_utf8_lossy(&first).contains("first-ok"));

        // Keep the tunnel/idle stream alive past every bootstrap deadline and
        // send a second request on the same connection.
        tokio::time::sleep(Duration::from_millis(280)).await;
        client
            .write_all(b"GET http://example.test/keepalive HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .await
            .unwrap();
        let second = read_until_contains(&mut client, b"second-ok").await;
        assert!(String::from_utf8_lossy(&second).contains("second-ok"));
        proxy_task.await.unwrap();
        let healthy = stats.snapshot();
        assert_eq!(healthy.timeouts_first_byte, 0);
        assert_eq!(healthy.timeouts_http_header, 0);
        assert_eq!(healthy.timeouts_tls_record, 0);
        assert_eq!(healthy.timeouts_preamble, 0);
        assert_eq!(healthy.timeouts_proxy_handshake, 0);
        assert_eq!(healthy.peak_active_connections, 1);
        drop(client);
        wait_for_stats(
            &stats,
            |snapshot| snapshot.active_connections == 0 && snapshot.finished_total == 1,
            Duration::from_secs(2),
            "keepalive connection cleanup",
        )
        .await;
        server.abort();
    }

    #[tokio::test]
    async fn established_tls_tunnel_survives_idle_longer_than_bootstrap_timeouts() {
        let hello = tls_client_hello("example.test");
        let expected_hello = hello.clone();
        let hello_len = hello.len();
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let config = timeout_config(1);
        let stats = config.stats.clone();
        let (addr, server) = spawn_adapter(proxy_addr, config).await;

        let proxy_task = tokio::spawn(async move {
            let (mut upstream, _) = proxy_listener.accept().await.unwrap();
            let mut pending = Vec::new();
            // CONNECT request headers
            loop {
                if let Some(end) = find_header_end(&pending) {
                    let head = String::from_utf8_lossy(&pending[..end]).to_string();
                    assert!(head.starts_with("CONNECT example.test:443 HTTP/1.1"));
                    pending.drain(..end);
                    break;
                }
                let mut chunk = [0u8; 1024];
                let n = upstream.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                pending.extend_from_slice(&chunk[..n]);
            }
            upstream
                .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
                .await
                .unwrap();
            // Forwarded ClientHello bytes
            while pending.len() < hello_len {
                let mut chunk = [0u8; 1024];
                let n = upstream.read(&mut chunk).await.unwrap();
                assert!(n > 0);
                pending.extend_from_slice(&chunk[..n]);
            }
            assert!(pending.starts_with(&expected_hello));
            // Wait for delayed application bytes after the TLS bootstrap
            // timeout; the tunnel must stay alive.
            let mut app = [0u8; 4];
            upstream.read_exact(&mut app).await.unwrap();
            assert_eq!(&app, b"ping");
            upstream.write_all(b"pong").await.unwrap();
        });

        let mut client = TcpStream::connect(addr).await.unwrap();
        client.write_all(&hello).await.unwrap();
        tokio::time::sleep(Duration::from_millis(280)).await;
        client.write_all(b"ping").await.unwrap();
        let mut response = [0u8; 4];
        tokio::time::timeout(Duration::from_secs(3), client.read_exact(&mut response))
            .await
            .expect("timed out waiting for tunneled response")
            .unwrap();
        assert_eq!(&response, b"pong");
        proxy_task.await.unwrap();
        let healthy = stats.snapshot();
        assert_eq!(healthy.timeouts_first_byte, 0);
        assert_eq!(healthy.timeouts_tls_record, 0);
        assert_eq!(healthy.timeouts_proxy_handshake, 0);
        assert_eq!(healthy.peak_active_connections, 1);
        drop(client);
        wait_for_stats(
            &stats,
            |snapshot| snapshot.active_connections == 0 && snapshot.finished_total == 1,
            Duration::from_secs(2),
            "TLS tunnel cleanup",
        )
        .await;
        server.abort();
    }
}
