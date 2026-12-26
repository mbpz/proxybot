//! Transparent interception adapter.
//!
//! `pf` redirects device :80/:443 traffic to this listener. The adapter peeks at
//! the first bytes, discovers the destination host from TLS SNI or the HTTP Host
//! header, then hands the connection to the explicit MITM proxy on localhost by
//! synthesizing a CONNECT / absolute-form request. This keeps the mature
//! hudsucker MITM engine as the single interception implementation.

use crate::gateway_handoff::{HandoffPeer, HandoffRuntime, HANDOFF_HEADER_CANONICAL};
use anyhow::{Context, Result};
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MAX_PEEK: usize = 16 * 1024;
const MAX_TRANSPARENT_CONNECTIONS: usize = 256;
const WIREGUARD_PREAMBLE: &str = "PBWG1 ";
const WIREGUARD_PREAMBLE_MAGIC: &[u8] = b"PBWG1";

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
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind transparent listener on {listen}"))?;
    tracing::info!(%listen, %proxy, "transparent adapter listening");
    let limiter = Arc::new(tokio::sync::Semaphore::new(MAX_TRANSPARENT_CONNECTIONS));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, "transparent accept failed");
                continue;
            }
        };
        let Ok(permit) = limiter.clone().try_acquire_owned() else {
            tracing::warn!(%peer, "transparent connection limit reached; dropping client");
            drop(stream);
            continue;
        };
        let handoff = handoff.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(error) = handle(stream, proxy, handoff.as_ref(), tls_port).await {
                tracing::debug!(%peer, %error, "transparent connection closed");
            }
        });
    }
}

async fn handle(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&HandoffRuntime>,
    tls_port: u16,
) -> io::Result<()> {
    let mut head = [0_u8; MAX_PEEK];
    let mut peeked = 0;
    while peeked < 5 {
        let n = client.peek(&mut head[peeked..]).await?;
        if n == 0 {
            return Ok(());
        }
        peeked += n;
        if peeked >= 5 {
            break;
        }
    }

    let mut peer_token: Option<String> = None;
    if &head[..5] == WIREGUARD_PREAMBLE_MAGIC {
        // Native WireGuard handoff: consume exactly one bounded preamble line
        // carrying an HMAC-authenticated, typed peer token. A forged preamble
        // is rejected; it never falls back to an unauthenticated identity.
        let mut line = Vec::new();
        let mut byte = [0_u8; 1];
        loop {
            client.read_exact(&mut byte).await?;
            if byte[0] == b'\n' {
                break;
            }
            if byte[0] != b'\r' {
                line.push(byte[0]);
            }
            if line.len() > 8 * 1024 {
                return Ok(());
            }
        }
        let Ok(line_text) = std::str::from_utf8(&line) else {
            return Ok(());
        };
        let Some(token) = line_text.strip_prefix(WIREGUARD_PREAMBLE) else {
            return Ok(());
        };
        let Some(runtime) = handoff else {
            tracing::warn!("WireGuard handoff token received without a configured verifier");
            return Ok(());
        };
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        let Ok(verified) = runtime.verify_token(token, now_ms) else {
            tracing::debug!("rejected unauthenticated WireGuard handoff preamble");
            return Ok(());
        };
        if !matches!(verified.peer(), HandoffPeer::WireGuardPeer { .. }) {
            tracing::debug!("rejected non-WireGuard token in WireGuard preamble");
            return Ok(());
        }
        peer_token = Some(token.to_string());
        head = [0_u8; MAX_PEEK];
        peeked = 0;
        while peeked < 5 {
            let n = client.peek(&mut head[peeked..]).await?;
            if n == 0 {
                return Ok(());
            }
            peeked += n;
            if peeked >= 5 {
                break;
            }
        }
    }

    if head[0] == 0x16 && head[1] == 0x03 {
        let record_len = u16::from_be_bytes([head[3], head[4]]) as usize + 5;
        if record_len > MAX_PEEK {
            return Ok(());
        }
        // peek did not consume; read exactly the ClientHello record.
        let mut hello = vec![0_u8; record_len];
        client.read_exact(&mut hello).await?;
        let Some(sni) = parse_sni(&hello) else {
            tracing::debug!("TLS connection without SNI; skipping");
            return Ok(());
        };
        return tls_via_proxy(client, proxy, &sni, &hello, peer_token.as_deref(), tls_port).await;
    }

    if looks_like_http(&head[..peeked.min(head.len())]) {
        return http_via_proxy(client, proxy, handoff, peer_token.as_deref()).await;
    }

    Ok(())
}

async fn tls_via_proxy(
    mut client: TcpStream,
    proxy: SocketAddr,
    sni: &str,
    hello: &[u8],
    peer_token: Option<&str>,
    tls_port: u16,
) -> io::Result<()> {
    let mut upstream = TcpStream::connect(proxy).await?;
    let mut connect = format!(
        "CONNECT {sni}:{tls_port} HTTP/1.1\r\nHost: {sni}:{tls_port}\r\nProxy-Connection: keep-alive\r\n"
    );
    if let Some(token) = peer_token {
        connect.push_str(&format!("{HANDOFF_HEADER_CANONICAL}: {token}\r\n"));
    }
    connect.push_str("\r\n");
    upstream.write_all(connect.as_bytes()).await?;
    let mut response = Vec::new();
    if !read_until_headers(&mut upstream, &mut response).await? {
        return Ok(());
    }
    if !response.starts_with(b"HTTP/1.1 200") && !response.starts_with(b"HTTP/1.0 200") {
        tracing::debug!(sni, "proxy refused CONNECT");
        return Ok(());
    }
    upstream.write_all(hello).await?;
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

async fn http_via_proxy(
    mut client: TcpStream,
    proxy: SocketAddr,
    handoff: Option<&HandoffRuntime>,
    peer_token: Option<&str>,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let n = client.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(index) = find_header_end(&buffer) {
            break index;
        }
        if buffer.len() > MAX_PEEK {
            return Ok(());
        }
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

    let mut upstream = TcpStream::connect(proxy).await?;
    upstream.write_all(rewritten.as_bytes()).await?;
    if !rest.is_empty() {
        upstream.write_all(rest).await?;
    }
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
            .sign(HandoffPeer::tun_source_ip("192.168.3.10".parse().unwrap(), None))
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
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            )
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
}
