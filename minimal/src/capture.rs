//! Lite adapter over `proxybot-engine`'s capture runtime.
//!
//! The Hudsucker HTTP/WS/TLS capture handler and capture sink contract now live
//! in `proxybot-engine::runtime::capture`. This adapter binds the engine handler
//! to Lite's authenticated `HandoffRuntime` and keeps the existing module/type
//! names used by `main.rs`, `wireguard_runtime.rs` and tests.

use crate::gateway_handoff::{HandoffRuntime, VerifiedHandoff};

#[allow(unused_imports)]
pub use proxybot_engine::runtime::capture::{
    CaptureHandler as EngineCaptureHandler, CaptureSink, CaptureState as EngineCaptureState,
    ConnectionIdentity,
};

/// Lite capture state specialized to the authenticated gateway handoff runtime.
pub type CaptureState = EngineCaptureState<HandoffRuntime>;

/// Lite capture handler specialized to the authenticated gateway handoff runtime.
pub type CaptureHandler = EngineCaptureHandler<HandoffRuntime>;

impl proxybot_engine::HandoffProvider for HandoffRuntime {
    type Verified = VerifiedHandoff;

    fn verify_provider_token(&self, token: &str, at_ms: i64) -> Result<Self::Verified, String> {
        verify_handoff_runtime_token(self, token, at_ms)
    }

    fn take_provider_in_memory(&self, connection_key: &str, at_ms: i64) -> Option<Self::Verified> {
        take_handoff_runtime_in_memory(self, connection_key, at_ms)
    }

    fn sign_unknown_provider_token(&self, at_ms: i64) -> Result<String, String> {
        sign_handoff_runtime_unknown(self, at_ms)
    }
}

fn verify_handoff_runtime_token(
    runtime: &HandoffRuntime,
    token: &str,
    at_ms: i64,
) -> Result<VerifiedHandoff, String> {
    runtime
        .verify_token(token, at_ms)
        .map_err(|error| error.to_string())
}

fn take_handoff_runtime_in_memory(
    runtime: &HandoffRuntime,
    connection_key: &str,
    at_ms: i64,
) -> Option<VerifiedHandoff> {
    runtime.take_in_memory(connection_key, at_ms)
}

fn sign_handoff_runtime_unknown(runtime: &HandoffRuntime, at_ms: i64) -> Result<String, String> {
    runtime
        .sign_gateway_unknown_token(at_ms)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod metadata_tests {
    use super::*;
    use crate::ca;
    use crate::gateway_handoff::{
        HandoffPeer, HandoffRuntime, HandoffSigner, HANDOFF_HEADER_CANONICAL,
    };
    use crate::rules::Rules;
    use crate::store::{ListFilter, Store};
    use hudsucker::certificate_authority::RcgenAuthority;
    use hudsucker::Proxy;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::RwLock;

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
            let state = Arc::new(CaptureState {
                store: store.clone(),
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
        let state = Arc::new(CaptureState {
            store,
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
        assert_eq!(handler.connection_source_type(), Some("gateway"));
        let identity = handler
            .connection_identity()
            .expect("verified handoff resolves an identity");
        assert_eq!(identity.client_ip, "10.7.0.10");
        assert_eq!(identity.identity_source, "wireguard_peer");
        assert_eq!(identity.confidence, "confirmed");
        assert!(identity.device_id.is_some());
        let _ = std::fs::remove_file(&path);
    }
}
