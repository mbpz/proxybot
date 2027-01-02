//! MIN-48 engine runtime integration contracts: real HTTP/WS/TLS capture over
//! the engine-owned Hudsucker proxy + transparent adapter, CA reuse, bounded
//! engine admission config, shutdown/join, listener/port release and restart.

use base64::Engine as _;
use hudsucker::futures::{SinkExt, StreamExt};
use hudsucker::tokio_tungstenite::tungstenite::Message;
use proxybot_core::{CoreError, ListFilter, Query, QueryResponse, RequestSummary};
use proxybot_engine::runtime::ca::CaMaterial;
use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, Rules,
    RuntimeConfig,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    dir: PathBuf,
}

impl TempEnv {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-engine-runtime-{name}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("history.sqlite")
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn reserve_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn assert_port_released(addr: SocketAddr) {
    std::net::TcpListener::bind(addr).unwrap_or_else(|error| {
        panic!("port {addr} was not released after runtime shutdown: {error}")
    });
}

fn open_engine(env: &TempEnv, capacity: usize) -> Arc<Engine> {
    Arc::new(
        Engine::open_with_config(
            &env.db_path(),
            EngineConfig::new("2.1.1").with_request_capacity(capacity),
        )
        .unwrap(),
    )
}

async fn start_runtime(
    env: &TempEnv,
    engine: Arc<Engine>,
    proxy_port: u16,
    transparent_port: u16,
    tls_port: u16,
    upstream_roots: Vec<Vec<u8>>,
) -> CaptureRuntime<NoHandoff> {
    start_runtime_with_rules(
        env,
        engine,
        proxy_port,
        transparent_port,
        tls_port,
        upstream_roots,
        Arc::new(RwLock::new(Rules::default())),
    )
    .await
}

async fn start_runtime_with_rules(
    env: &TempEnv,
    engine: Arc<Engine>,
    proxy_port: u16,
    transparent_port: u16,
    tls_port: u16,
    upstream_roots: Vec<Vec<u8>>,
    rules: Arc<RwLock<Rules>>,
) -> CaptureRuntime<NoHandoff> {
    let sink: Arc<dyn CaptureSink> = engine.clone();
    let control: Arc<dyn EngineControl> = engine.clone();
    let mut config = RuntimeConfig::new(
        ([127, 0, 0, 1], proxy_port).into(),
        ([127, 0, 0, 1], transparent_port).into(),
        ([127, 0, 0, 1], proxy_port).into(),
        &env.dir,
        sink,
        control,
        rules,
        Arc::new(RwLock::new(Vec::new())),
        NoHandoff,
    )
    .with_tls_port(tls_port)
    .with_join_timeout(Duration::from_secs(2));
    for root in upstream_roots {
        config = config.with_upstream_tls_root(root);
    }
    CaptureRuntime::start(config).await.unwrap()
}

async fn wait_for_row(engine: &Engine, path: &str) -> RequestSummary {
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
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("request path {path} was not captured");
}

async fn wait_for_response_body(engine: &Engine, id: i64, expected: &str) {
    for _ in 0..400 {
        if let Ok(QueryResponse::Request(Some(detail))) = engine.query(Query::RequestDetail { id })
        {
            if let Some(body) = detail.resp_body {
                if body.text.contains(expected) {
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("response body for request {id} did not contain {expected:?}");
}

async fn spawn_http_upstream() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 2048];
                loop {
                    match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
                        .await
                    {
                        Ok(Ok(0)) | Err(_) => break,
                        Ok(Ok(n)) => {
                            buffer.extend_from_slice(&chunk[..n]);
                            if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Ok(Err(_)) => break,
                    }
                }
                let text = String::from_utf8_lossy(&buffer);
                let path = text.split_whitespace().nth(1).unwrap_or("/").to_string();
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
    (addr, handle)
}

async fn read_to_end_async(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => bytes.extend_from_slice(&chunk[..n]),
            Ok(Err(_)) => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn proxy_http_get(proxy: SocketAddr, upstream: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(proxy).await.unwrap();
    let request = format!(
        "GET http://{upstream}{path} HTTP/1.1\r\nHost: {upstream}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    read_to_end_async(&mut stream).await
}

/// Upstream that reads the full request body (Content-Length) and echoes it as
/// the response body, so a client-side receive proves forwarding was intact.
async fn spawn_http_echo_upstream() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut content_length = None;
                loop {
                    let n =
                        match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
                            .await
                        {
                            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                            Ok(Ok(n)) => n,
                        };
                    buffer.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buffer[..pos]);
                        content_length = Some(
                            head.lines()
                                .find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    if name.eq_ignore_ascii_case("content-length") {
                                        value.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0),
                        );
                        if buffer.len() >= pos + 4 + content_length.unwrap_or(0) {
                            break;
                        }
                    }
                }
                let head_end = buffer
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|pos| pos + 4)
                    .unwrap_or(buffer.len());
                let length = content_length.unwrap_or(0);
                let body_bytes = &buffer[head_end..(head_end + length).min(buffer.len())];
                let body = format!("echo:{}", String::from_utf8_lossy(body_bytes));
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
    (addr, handle)
}

async fn proxy_post_with_body(
    proxy: SocketAddr,
    upstream: SocketAddr,
    path: &str,
    body: &str,
) -> String {
    let mut stream = TcpStream::connect(proxy).await.unwrap();
    let request = format!(
        "POST http://{upstream}{path} HTTP/1.1\r\nHost: {upstream}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    read_to_end_async(&mut stream).await
}

async fn transparent_http_get(transparent: SocketAddr, upstream: SocketAddr, path: &str) -> String {
    let mut stream = TcpStream::connect(transparent).await.unwrap();
    let request = format!(
        "GET http://{upstream}{path} HTTP/1.1\r\nHost: {upstream}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    read_to_end_async(&mut stream).await
}

async fn read_async_http_head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut byte))
            .await
            .expect("timed out reading HTTP headers")
            .unwrap();
        if n == 0 {
            break;
        }
        bytes.push(byte[0]);
        assert!(bytes.len() <= 16 * 1024, "HTTP headers exceeded test bound");
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn read_std_http_head(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    let mut byte = [0u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        let n = stream.read(&mut byte).unwrap();
        if n == 0 {
            break;
        }
        bytes.push(byte[0]);
        assert!(bytes.len() <= 16 * 1024, "HTTP headers exceeded test bound");
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn pem_to_der(cert_pem: &str) -> Vec<u8> {
    let body: String = cert_pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(body)
        .unwrap()
}

fn tls_server_config(ca: &CaMaterial, ca_key_pem: &str) -> Arc<hudsucker::rustls::ServerConfig> {
    use hudsucker::rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, Issuer, KeyPair};
    use hudsucker::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let ca_key = KeyPair::from_pem(ca_key_pem).unwrap();
    let issuer = Issuer::from_ca_cert_pem(&ca.cert_pem, ca_key).unwrap();
    let server_key = KeyPair::generate().unwrap();
    let mut params = CertificateParams::new(vec!["localhost".to_string()]).unwrap();
    params
        .distinguished_name
        .push(DnType::CommonName, "ProxyBot MIN-48 runtime TLS upstream");
    params
        .extended_key_usages
        .push(ExtendedKeyUsagePurpose::ServerAuth);
    let cert = params.signed_by(&server_key, &issuer).unwrap();
    let cert_der = cert.der().clone();
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server_key.serialize_der()));
    Arc::new(
        hudsucker::rustls::ServerConfig::builder_with_provider(Arc::new(
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der)
        .unwrap(),
    )
}

struct TlsUpstream {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl TlsUpstream {
    fn start(ca: &CaMaterial, ca_key_pem: &str) -> Self {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let server_config = tls_server_config(ca, ca_key_pem);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let thread = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let connection =
                            hudsucker::rustls::ServerConnection::new(server_config.clone())
                                .unwrap();
                        let mut tls = hudsucker::rustls::StreamOwned::new(connection, stream);
                        let mut request = Vec::new();
                        let mut buffer = [0u8; 4096];
                        loop {
                            match tls.read(&mut buffer) {
                                Ok(0) => break,
                                Ok(length) => {
                                    request.extend_from_slice(&buffer[..length]);
                                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        let body = "tls-ok";
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = tls.write_all(response.as_bytes());
                        let _ = tls.flush();
                        tls.conn.send_close_notify();
                        let _ = tls.conn.write_tls(&mut tls.sock);
                        let _ = tls.sock.flush();
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for TlsUpstream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn tls_client_config(ca: &CaMaterial) -> Arc<hudsucker::rustls::ClientConfig> {
    use hudsucker::rustls::pki_types::CertificateDer;
    let mut roots = hudsucker::rustls::RootCertStore::empty();
    roots
        .add(CertificateDer::from(pem_to_der(&ca.cert_pem)))
        .unwrap();
    Arc::new(
        hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth(),
    )
}

fn tls_request(
    stream: std::net::TcpStream,
    client_config: Arc<hudsucker::rustls::ClientConfig>,
    path: &str,
) -> String {
    use std::io::{Read as _, Write as _};
    let server_name = hudsucker::rustls::pki_types::ServerName::try_from("localhost").unwrap();
    let connection = hudsucker::rustls::ClientConnection::new(client_config, server_name).unwrap();
    let mut tls = hudsucker::rustls::StreamOwned::new(connection, stream);
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    tls.write_all(request.as_bytes()).unwrap();
    tls.flush().unwrap();
    let mut response = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match tls.read(&mut buffer) {
            Ok(0) => break,
            Ok(length) => response.extend_from_slice(&buffer[..length]),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => panic!("TLS client read failed: {error}"),
        }
    }
    String::from_utf8_lossy(&response).into_owned()
}

async fn spawn_ws_upstream() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let Ok((stream, _)) = listener.accept().await else {
            return;
        };
        let Ok(mut ws) = hudsucker::tokio_tungstenite::accept_async(stream).await else {
            return;
        };
        while let Some(Ok(message)) = ws.next().await {
            match message {
                Message::Text(text) => {
                    if ws
                        .send(Message::text(format!("echo:{}", text.as_str())))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    (addr, handle)
}

fn masked_text_frame(text: &str) -> Vec<u8> {
    let payload = text.as_bytes();
    assert!(payload.len() < 126);
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    let mut frame = vec![0x81, 0x80 | payload.len() as u8];
    frame.extend_from_slice(&mask);
    for (index, byte) in payload.iter().enumerate() {
        frame.push(byte ^ mask[index % 4]);
    }
    frame
}

async fn read_ws_text(stream: &mut TcpStream) -> String {
    let mut head = [0u8; 2];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut head))
        .await
        .expect("timed out reading WebSocket frame header")
        .unwrap();
    assert_eq!(head[0] & 0x0f, 1, "expected text frame");
    let length = (head[1] & 0x7f) as usize;
    assert!(length < 126);
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).await.unwrap();
    String::from_utf8(payload).unwrap()
}

async fn wait_for_ws_frames(engine: &Engine, host: &str) -> Vec<proxybot_core::WsFrameRecord> {
    for _ in 0..400 {
        if let Ok(QueryResponse::WsFrames(frames)) = engine.query(Query::WsFrames {
            host: host.to_string(),
            limit: 500,
        }) {
            let has_c2s = frames
                .iter()
                .any(|frame| frame.direction == "c2s" && frame.payload == "hello");
            let has_s2c = frames
                .iter()
                .any(|frame| frame.direction == "s2c" && frame.payload == "echo:hello");
            if has_c2s && has_s2c {
                return frames;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("WebSocket frames were not captured for host {host}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_http_and_websocket_capture_with_shutdown_and_port_release() {
    let env = TempEnv::new("http-ws");
    let engine = open_engine(&env, 16);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(
        &env,
        engine.clone(),
        proxy_port,
        transparent_port,
        443,
        Vec::new(),
    )
    .await;
    assert_eq!(runtime.proxy_addr().port(), proxy_port);
    assert_eq!(runtime.transparent_addr().port(), transparent_port);
    assert_eq!(runtime.ca_cert_pem(), runtime.ca_material().cert_pem);
    assert_eq!(engine.metrics().request_capacity, 16);

    let (upstream_addr, http_upstream) = spawn_http_upstream().await;
    let response = proxy_http_get(runtime.proxy_addr(), upstream_addr, "/http-runtime").await;
    assert!(
        response.contains("200 OK") && response.contains("ok /http-runtime"),
        "unexpected explicit HTTP response: {response}"
    );
    let transparent_response = transparent_http_get(
        runtime.transparent_addr(),
        upstream_addr,
        "/transparent-runtime",
    )
    .await;
    assert!(
        transparent_response.contains("200 OK")
            && transparent_response.contains("ok /transparent-runtime"),
        "unexpected transparent HTTP response: {transparent_response}"
    );

    let http_row = wait_for_row(&engine, "/http-runtime").await;
    assert_eq!(http_row.host, "127.0.0.1");
    assert_eq!(http_row.method, "GET");
    assert_eq!(http_row.status, Some(200));
    assert_eq!(http_row.scheme, "http");
    assert_eq!(http_row.source_type, "local_proxy");
    assert_eq!(http_row.client_ip.as_deref(), Some("127.0.0.1"));
    wait_for_response_body(&engine, http_row.id, "ok /http-runtime").await;

    let transparent_row = wait_for_row(&engine, "/transparent-runtime").await;
    assert_eq!(transparent_row.host, "127.0.0.1");
    assert_eq!(transparent_row.status, Some(200));
    assert_eq!(transparent_row.source_type, "local_proxy");
    wait_for_response_body(&engine, transparent_row.id, "ok /transparent-runtime").await;

    let (ws_addr, ws_upstream) = spawn_ws_upstream().await;
    let mut ws = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    let upgrade = format!(
        "GET http://{ws_addr}/ws HTTP/1.1\r\nHost: {ws_addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(upgrade.as_bytes()).await.unwrap();
    let response_head = read_async_http_head(&mut ws).await;
    assert!(
        response_head.starts_with("HTTP/1.1 101"),
        "proxy refused websocket upgrade: {response_head}"
    );
    ws.write_all(&masked_text_frame("hello")).await.unwrap();
    let echoed = read_ws_text(&mut ws).await;
    assert_eq!(echoed, "echo:hello");
    drop(ws);

    let frames = wait_for_ws_frames(&engine, "127.0.0.1").await;
    assert!(frames.iter().any(|frame| {
        frame.direction == "c2s" && frame.opcode == 1 && frame.encoding == "utf8"
    }));
    let QueryResponse::WsHosts(hosts) = engine.query(Query::WsHosts).unwrap() else {
        panic!("expected ws hosts");
    };
    assert!(hosts.iter().any(|host| host.host == "127.0.0.1"));

    runtime.shutdown().await.unwrap();
    // Second shutdown is idempotent.
    runtime.shutdown().await.unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    assert_port_released(([127, 0, 0, 1], transparent_port).into());

    http_upstream.abort();
    ws_upstream.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runtime_tls_mitm_capture_and_restart_preserves_history() {
    let env = TempEnv::new("tls");
    // Pre-create the CA so the local upstream and proxy share one trusted CA;
    // runtime startup must reload this exact persisted pair.
    let ca = proxybot_engine::runtime::ca::load_or_create(&env.dir).unwrap();
    let ca_key_pem = std::fs::read_to_string(env.dir.join("ca.key")).unwrap();
    let tls_upstream = TlsUpstream::start(&ca, &ca_key_pem);
    let upstream_port = tls_upstream.addr.port();

    let engine = open_engine(&env, 8);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(
        &env,
        engine.clone(),
        proxy_port,
        transparent_port,
        upstream_port,
        vec![pem_to_der(&ca.cert_pem)],
    )
    .await;
    assert_eq!(runtime.ca_cert_pem(), ca.cert_pem);

    let client_config = tls_client_config(&ca);

    // Explicit CONNECT TLS MITM.
    let mut explicit_stream = std::net::TcpStream::connect(runtime.proxy_addr()).unwrap();
    explicit_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    {
        use std::io::Write as _;
        let connect = format!(
            "CONNECT localhost:{upstream_port} HTTP/1.1\r\nHost: localhost:{upstream_port}\r\n\r\n"
        );
        explicit_stream.write_all(connect.as_bytes()).unwrap();
        let head = read_std_http_head(&mut explicit_stream);
        assert!(
            head.starts_with("HTTP/1.1 200"),
            "proxy refused CONNECT: {head}"
        );
    }
    let response = tls_request(explicit_stream, client_config.clone(), "/tls-explicit");
    assert!(
        response.contains("200 OK") && response.contains("tls-ok"),
        "unexpected explicit TLS response: {response}"
    );

    // Transparent TLS path: ClientHello SNI -> synthesized CONNECT -> MITM.
    let transparent_stream = std::net::TcpStream::connect(runtime.transparent_addr()).unwrap();
    transparent_stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let response = tls_request(transparent_stream, client_config, "/tls-transparent");
    assert!(
        response.contains("200 OK") && response.contains("tls-ok"),
        "unexpected transparent TLS response: {response}"
    );

    for path in ["/tls-explicit", "/tls-transparent"] {
        let row = wait_for_row(&engine, path).await;
        assert_eq!(row.host, "localhost", "path={path}");
        assert_eq!(row.scheme, "https", "path={path}");
        assert_eq!(row.status, Some(200), "path={path}");
        wait_for_response_body(&engine, row.id, "tls-ok").await;
    }
    let QueryResponse::TlsHosts(tls_hosts) = engine.query(Query::TlsHosts).unwrap() else {
        panic!("expected tls hosts");
    };
    assert!(tls_hosts.iter().any(|host| host.host == "localhost"));

    // Exercise the signal_shutdown + join lifecycle path explicitly.
    runtime.signal_shutdown();
    runtime.join().await.unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    assert_port_released(([127, 0, 0, 1], transparent_port).into());
    drop(runtime);
    drop(engine);

    // Restart on the same ports and SQLite path after shutdown.
    let restarted_engine = open_engine(&env, 4);
    let mut restarted = start_runtime(
        &env,
        restarted_engine.clone(),
        proxy_port,
        transparent_port,
        443,
        Vec::new(),
    )
    .await;
    let (upstream_addr, http_upstream) = spawn_http_upstream().await;
    let response = proxy_http_get(restarted.proxy_addr(), upstream_addr, "/after-restart").await;
    assert!(
        response.contains("200 OK") && response.contains("ok /after-restart"),
        "unexpected restarted proxy response: {response}"
    );
    wait_for_row(&restarted_engine, "/after-restart").await;
    let QueryResponse::Requests(page) = restarted_engine
        .query(Query::ListRequests {
            filter: ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected requests");
    };
    assert!(page.items.iter().any(|row| row.path == "/tls-explicit"));
    assert!(page.items.iter().any(|row| row.path == "/tls-transparent"));
    assert_eq!(restarted_engine.metrics().request_capacity, 4);

    restarted.shutdown().await.unwrap();
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    assert_port_released(([127, 0, 0, 1], transparent_port).into());
    http_upstream.abort();
}

/// MIN-99: with the runtime-only `Rules::set_metadata_only(true)` switch on,
/// concurrent HTTP request/response bodies and WebSocket payloads are forwarded
/// unchanged but never persisted. After flipping the shared `Rules` value off,
/// newly captured bodies and WS payloads are persisted again. This drives the
/// real Hudsucker proxy, capture handler, Engine store and WebSocket pipeline.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn metadata_only_concurrent_http_body_and_websocket_payloads_are_not_persisted() {
    let env = TempEnv::new("metadata-concurrent");
    let engine = open_engine(&env, 64);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut initial_rules = Rules::default();
    initial_rules.set_metadata_only(true);
    let rules = Arc::new(RwLock::new(initial_rules));
    let mut runtime = start_runtime_with_rules(
        &env,
        engine.clone(),
        proxy_port,
        transparent_port,
        443,
        Vec::new(),
        rules.clone(),
    )
    .await;

    let http_count = 16usize;
    let ws_count = 3usize;
    let frames_per_ws = 12usize;
    let (http_upstream_addr, http_upstream) = spawn_http_echo_upstream().await;
    let mut ws_upstreams = Vec::new();
    let mut ws_addrs = Vec::new();
    for _ in 0..ws_count {
        let (addr, handle) = spawn_ws_upstream().await;
        ws_addrs.push(addr);
        ws_upstreams.push(handle);
    }

    // Start all HTTP and WebSocket clients before awaiting any of them so
    // requests, responses and WS frames overlap under metadata-only.
    let mut http_tasks = Vec::new();
    for index in 0..http_count {
        let proxy = runtime.proxy_addr();
        http_tasks.push(tokio::spawn(async move {
            let path = format!("/meta-concurrent-{index}");
            let body = format!("secret-request-body-{index}");
            let response = proxy_post_with_body(proxy, http_upstream_addr, &path, &body).await;
            (path, body, response)
        }));
    }
    let mut ws_tasks = Vec::new();
    for (conn, addr) in ws_addrs.iter().copied().enumerate() {
        let proxy = runtime.proxy_addr();
        ws_tasks.push(tokio::spawn(async move {
            let mut ws = TcpStream::connect(proxy).await.unwrap();
            let upgrade = format!(
                "GET http://{addr}/ws-meta-{conn} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
            );
            ws.write_all(upgrade.as_bytes()).await.unwrap();
            let head = read_async_http_head(&mut ws).await;
            assert!(
                head.starts_with("HTTP/1.1 101"),
                "proxy refused websocket upgrade: {head}"
            );
            for index in 0..frames_per_ws {
                let text = format!("meta-payload-{conn}-{index}");
                ws.write_all(&masked_text_frame(&text)).await.unwrap();
                let echoed = read_ws_text(&mut ws).await;
                assert_eq!(
                    echoed,
                    format!("echo:{text}"),
                    "websocket payload must be forwarded unchanged under metadata-only"
                );
            }
            drop(ws);
        }));
    }

    let mut expected_paths = Vec::new();
    for task in http_tasks {
        let (path, body, response) = task.await.unwrap();
        assert!(
            response.contains("200 OK"),
            "HTTP forward failed under metadata-only: {response}"
        );
        assert!(
            response.contains(&format!("echo:{body}")),
            "request/response body must be forwarded unchanged under metadata-only: {response}"
        );
        expected_paths.push(path);
    }
    for task in ws_tasks {
        task.await.unwrap();
    }

    let mut rows = Vec::new();
    for path in &expected_paths {
        rows.push(wait_for_row(&engine, path).await);
    }
    // Give any stray background persistence a moment to (not) land.
    tokio::time::sleep(Duration::from_millis(150)).await;
    for row in &rows {
        assert_eq!(row.status, Some(200));
        let QueryResponse::Request(Some(detail)) =
            engine.query(Query::RequestDetail { id: row.id }).unwrap()
        else {
            panic!("request detail {} missing", row.id);
        };
        assert!(
            detail.req_body.is_none(),
            "metadata-only must not persist a request body: {}",
            detail.summary.path
        );
        assert!(
            detail.resp_body.is_none(),
            "metadata-only must not persist a response body: {}",
            detail.summary.path
        );
        assert_eq!(detail.req_body_state, "unavailable");
        assert!(detail
            .resp_headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("content-type")));
    }

    let expected_frames = ws_count * frames_per_ws * 2;
    let mut frames = Vec::new();
    for _ in 0..1000 {
        if let Ok(QueryResponse::WsFrames(found)) = engine.query(Query::WsFrames {
            host: "127.0.0.1".to_string(),
            limit: 2000,
        }) {
            // Size metadata comes from the real frame, so wait for every
            // client->server and echoed server->client frame to be recorded.
            let sized = found
                .iter()
                .filter(|frame| frame.size >= "meta-payload-0-0".len())
                .count();
            if sized >= expected_frames {
                frames = found;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        frames
            .iter()
            .filter(|frame| frame.size >= "meta-payload-0-0".len())
            .count()
            >= expected_frames,
        "expected at least {expected_frames} metadata-only WebSocket frames, got {}",
        frames.len()
    );
    for frame in &frames {
        assert_eq!(
            frame.payload, "",
            "metadata-only must not persist WebSocket payload: {frame:?}"
        );
        assert!(!frame.truncated);
        assert_eq!(frame.opcode, 1);
        assert_eq!(frame.encoding, "utf8");
        assert!(frame.size >= "meta-payload-0-0".len());
    }

    // Flip the shared runtime setting off: default behavior restores body and
    // WebSocket payload persistence for subsequent traffic without a restart.
    rules.write().await.set_metadata_only(false);
    let full_body = "full-request-body-after";
    let response = proxy_post_with_body(
        runtime.proxy_addr(),
        http_upstream_addr,
        "/full-after",
        full_body,
    )
    .await;
    assert!(response.contains(&format!("echo:{full_body}")));
    let full_row = wait_for_row(&engine, "/full-after").await;
    let mut full_detail = {
        let QueryResponse::Request(detail) = engine
            .query(Query::RequestDetail { id: full_row.id })
            .unwrap()
        else {
            panic!("expected request detail");
        };
        detail.expect("detail")
    };
    for _ in 0..400 {
        if let QueryResponse::Request(Some(detail)) = engine
            .query(Query::RequestDetail { id: full_row.id })
            .unwrap()
        {
            full_detail = detail;
            if full_detail.resp_body.is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(full_detail.req_body_state, "complete");
    assert_eq!(
        full_detail.req_body.as_ref().map(|body| body.text.as_str()),
        Some(full_body)
    );
    assert_eq!(
        full_detail.resp_body.as_ref().map(|body| body.text.clone()),
        Some(format!("echo:{full_body}"))
    );

    let (ws_after_addr, ws_after_upstream) = spawn_ws_upstream().await;
    let mut ws = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    let upgrade = format!(
        "GET http://{ws_after_addr}/ws-after HTTP/1.1\r\nHost: {ws_after_addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(upgrade.as_bytes()).await.unwrap();
    let head = read_async_http_head(&mut ws).await;
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    ws.write_all(&masked_text_frame("after-full-payload"))
        .await
        .unwrap();
    assert_eq!(read_ws_text(&mut ws).await, "echo:after-full-payload");
    drop(ws);
    let mut persisted_frame = false;
    for _ in 0..1000 {
        if let Ok(QueryResponse::WsFrames(found)) = engine.query(Query::WsFrames {
            host: "127.0.0.1".to_string(),
            limit: 2000,
        }) {
            if found
                .iter()
                .any(|frame| frame.payload == "after-full-payload")
                && found
                    .iter()
                    .any(|frame| frame.payload == "echo:after-full-payload")
            {
                persisted_frame = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        persisted_frame,
        "after turning metadata-only off, WS payloads must be persisted again"
    );

    runtime.shutdown().await.unwrap();
    let _ = engine.shutdown();
    let _ = engine.join();
    http_upstream.abort();
    for handle in ws_upstreams {
        handle.abort();
    }
    ws_after_upstream.abort();
}
