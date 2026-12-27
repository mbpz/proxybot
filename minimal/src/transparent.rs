//! Lite adapter over `proxybot-engine`'s transparent interception runtime.
//!
//! The first-byte/slowloris timeouts, SNI parsing, HTTP absolute-form rewrite,
//! WireGuard preamble verification and connection accounting now live in
//! `proxybot_engine::runtime::transparent`. Lite re-exports the runtime surface
//! and keeps the existing `crate::transparent::*` paths for `main.rs`, `sniff.rs`
//! and `wireguard_runtime.rs`.

use crate::gateway_handoff::HandoffRuntime;
use anyhow::Result;
#[allow(unused_imports)]
pub use proxybot_engine::runtime::transparent::{
    parse_sni, rewrite_http_head, serve_on_listener_with_shutdown, serve_with_tls_port,
    TransparentConfig, TransparentStats, TransparentStatsSnapshot,
};
use std::net::SocketAddr;
use tokio::net::TcpListener;

pub async fn serve(
    listen: SocketAddr,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
) -> Result<()> {
    proxybot_engine::runtime::transparent::serve(listen, proxy, handoff).await
}

pub async fn serve_on_listener(
    listener: TcpListener,
    proxy: SocketAddr,
    handoff: Option<HandoffRuntime>,
    tls_port: u16,
    config: TransparentConfig,
) -> Result<()> {
    proxybot_engine::runtime::transparent::serve_on_listener(
        listener, proxy, handoff, tls_port, config,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway_handoff::HandoffRuntime;
    use std::io;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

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

    const MAX_PEEK: usize = 16 * 1024;

    fn find_header_end(buffer: &[u8]) -> Option<usize> {
        buffer
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .map(|index| index + 4)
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
