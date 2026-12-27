//! Independent MIN-51 review PoCs for MIN-48 capture runtime shutdown.
//!
//! Run:
//!   cargo test --locked --manifest-path crates/Cargo.toml --test min51_review -- --nocapture

use hudsucker::futures::{SinkExt, StreamExt};
use hudsucker::tokio_tungstenite::tungstenite::Message;
use proxybot_core::{CoreError, Query};
use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, Rules,
    RuntimeConfig,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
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
            "proxybot-min51-review-{name}-{}-{}",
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

fn open_engine(env: &TempEnv) -> Arc<Engine> {
    Arc::new(
        Engine::open_with_config(
            &env.db_path(),
            EngineConfig::new("2.1.1").with_request_capacity(16),
        )
        .unwrap(),
    )
}

async fn start_runtime(
    env: &TempEnv,
    engine: Arc<Engine>,
    proxy_port: u16,
    transparent_port: u16,
) -> CaptureRuntime<NoHandoff> {
    let sink: Arc<dyn CaptureSink> = engine.clone();
    let control: Arc<dyn EngineControl> = engine.clone();
    let config = RuntimeConfig::new(
        ([127, 0, 0, 1], proxy_port).into(),
        ([127, 0, 0, 1], transparent_port).into(),
        ([127, 0, 0, 1], proxy_port).into(),
        &env.dir,
        sink,
        control,
        Arc::new(RwLock::new(Rules::default())),
        Arc::new(RwLock::new(Vec::new())),
        NoHandoff,
    )
    .with_join_timeout(Duration::from_millis(500));
    CaptureRuntime::start(config).await.unwrap()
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

async fn read_http_head(stream: &mut TcpStream) -> String {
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
        assert!(bytes.len() <= 16 * 1024, "HTTP headers exceeded bound");
    }
    String::from_utf8_lossy(&bytes).into_owned()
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
    tokio::time::timeout(Duration::from_secs(2), stream.read_exact(&mut head))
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

fn tls_client_hello_with_sni(sni: &[u8]) -> Vec<u8> {
    let mut sni_data = Vec::new();
    sni_data.extend_from_slice(&((sni.len() + 3) as u16).to_be_bytes());
    sni_data.push(0);
    sni_data.extend_from_slice(&(sni.len() as u16).to_be_bytes());
    sni_data.extend_from_slice(sni);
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
    let mut record = vec![0x16, 0x03, 0x01];
    record.extend_from_slice(&(handshake.len() as u16).to_be_bytes());
    record.extend_from_slice(&handshake);
    record
}

#[test]
fn sni_parser_rejects_crlf_and_control_bytes_but_accepts_dns_punycode() {
    let evil = b"good.test\r\nX-ProxyBot-Handoff: forged";
    let record = tls_client_hello_with_sni(evil);
    assert!(
        proxybot_engine::runtime::transparent::parse_sni(&record).is_none(),
        "CRLF/control bytes in SNI must be rejected before CONNECT/Host interpolation"
    );
    for bad in [
        b"bad host".as_slice(),
        b"evil\0.example".as_slice(),
        b"-bad.example".as_slice(),
        b"bad-.example".as_slice(),
        b"a..b".as_slice(),
    ] {
        let record = tls_client_hello_with_sni(bad);
        assert!(
            proxybot_engine::runtime::transparent::parse_sni(&record).is_none(),
            "invalid SNI must be rejected: {bad:?}"
        );
    }
    for good in ["example.com", "sub.example.com", "xn--bcher-kva.example"] {
        let record = tls_client_hello_with_sni(good.as_bytes());
        assert_eq!(
            proxybot_engine::runtime::transparent::parse_sni(&record),
            Some(good.to_string()),
            "valid DNS/punycode SNI must be preserved: {good}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_failure_releases_the_prebound_proxy_listener() {
    let env = TempEnv::new("start-failure-cleanup");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    // Hold the second port so CaptureRuntime::start binds the explicit proxy
    // listener first and then fails on the transparent listener.
    let held =
        std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], transparent_port))).unwrap();
    let sink: Arc<dyn CaptureSink> = engine.clone();
    let control: Arc<dyn EngineControl> = engine.clone();
    let config = RuntimeConfig::new(
        ([127, 0, 0, 1], proxy_port).into(),
        ([127, 0, 0, 1], transparent_port).into(),
        ([127, 0, 0, 1], proxy_port).into(),
        &env.dir,
        sink,
        control,
        Arc::new(RwLock::new(Rules::default())),
        Arc::new(RwLock::new(Vec::new())),
        NoHandoff,
    );
    assert!(CaptureRuntime::start(config).await.is_err());
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    drop(held);
    let _ = engine.shutdown();
    let _ = engine.join();
}

#[test]
fn ca_material_debug_is_redacted() {
    let dir = std::env::temp_dir().join(format!(
        "proxybot-min51-ca-debug-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let material = proxybot_engine::runtime::ca::load_or_create(&dir).unwrap();
    let debug = format!("{material:?}");
    assert!(
        !debug.contains("PRIVATE KEY") && !debug.contains("BEGIN PRIVATE KEY"),
        "CaMaterial Debug must not expose the private key PEM: {debug}"
    );
    assert!(
        debug.contains("redacted"),
        "Debug should show a redaction marker"
    );
    assert!(material.cert_pem.contains("BEGIN CERTIFICATE"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_body_collect_error_fails_closed_without_upstream_connection() {
    let env = TempEnv::new("body-error");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(&env, engine.clone(), proxy_port, transparent_port).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let mut client = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    let request = format!(
        "POST http://{upstream_addr}/body-error HTTP/1.1\r\nHost: {upstream_addr}\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhe"
    );
    client.write_all(request.as_bytes()).await.unwrap();
    // Close mid-body: Body::collect() in the capture handler must fail. The
    // fixed handler returns a gateway error and never connects upstream with
    // an empty body while retaining Content-Length: 5.
    drop(client);

    let accepted = tokio::time::timeout(Duration::from_millis(600), listener.accept()).await;
    assert!(
        accepted.is_err(),
        "malformed/body-error request reached upstream: {accepted:?}"
    );

    runtime.shutdown().await.unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
}

async fn spawn_tcp_echo_upstream() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut chunk = [0u8; 1024];
        loop {
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stream.write_all(&chunk[..n]).await.is_err() {
                        break;
                    }
                }
            }
        }
    });
    (addr, handle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_closes_idle_transparent_and_partial_http_connections() {
    let env = TempEnv::new("idle-http-transparent");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(&env, engine.clone(), proxy_port, transparent_port).await;

    let mut idle_transparent = TcpStream::connect(runtime.transparent_addr())
        .await
        .unwrap();
    let mut partial_http = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    partial_http
        .write_all(b"GET /partial HTTP/1.1\r\nHost: example.test\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    runtime.shutdown().await.unwrap();
    let mut byte = [0u8; 1];
    for (label, stream) in [
        ("transparent idle connection", &mut idle_transparent),
        ("partial HTTP connection", &mut partial_http),
    ] {
        match tokio::time::timeout(Duration::from_secs(2), stream.read(&mut byte)).await {
            Ok(Ok(0)) | Ok(Err(_)) => {}
            Ok(Ok(_)) => panic!("{label} returned data after runtime.shutdown"),
            Err(_) => panic!("{label} stayed open after runtime.shutdown"),
        }
    }
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    drop(idle_transparent);
    drop(partial_http);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_closes_active_connect_tunnel() {
    let env = TempEnv::new("connect-after-shutdown");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(&env, engine.clone(), proxy_port, transparent_port).await;

    let (echo_addr, echo_upstream) = spawn_tcp_echo_upstream().await;
    let mut tunnel = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    let connect = format!("CONNECT {echo_addr} HTTP/1.1\r\nHost: {echo_addr}\r\n\r\n");
    tunnel.write_all(connect.as_bytes()).await.unwrap();
    let head = read_http_head(&mut tunnel).await;
    assert!(head.starts_with("HTTP/1.1 200"), "CONNECT failed: {head}");

    tunnel.write_all(b"ping").await.unwrap();
    let mut buf = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(2), tunnel.read_exact(&mut buf))
        .await
        .expect("timed out before shutdown echo")
        .unwrap();
    assert_eq!(&buf, b"ping");

    runtime.shutdown().await.unwrap();
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    assert_port_released(([127, 0, 0, 1], proxy_port).into());

    // The dedicated runtime is torn down, so the old CONNECT tunnel must not
    // forward bytes after shutdown; it must hit EOF / reset or a write error.
    let write_result = tunnel.write_all(b"pong").await;
    if write_result.is_ok() {
        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(2), tunnel.read(&mut byte)).await;
        match read {
            Ok(Ok(0)) | Ok(Err(_)) => {}
            Ok(Ok(bytes)) => panic!("CONNECT tunnel forwarded {bytes} byte(s) after shutdown"),
            Err(_) => panic!("CONNECT tunnel stayed open after runtime.shutdown"),
        }
    }

    drop(tunnel);
    echo_upstream.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_closes_active_websocket_tunnel() {
    let env = TempEnv::new("ws-after-shutdown");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let mut runtime = start_runtime(&env, engine.clone(), proxy_port, transparent_port).await;

    let (ws_addr, ws_upstream) = spawn_ws_upstream().await;
    let mut ws = TcpStream::connect(runtime.proxy_addr()).await.unwrap();
    let upgrade = format!(
        "GET http://{ws_addr}/ws HTTP/1.1\r\nHost: {ws_addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(upgrade.as_bytes()).await.unwrap();
    let head = read_http_head(&mut ws).await;
    assert!(head.starts_with("HTTP/1.1 101"), "upgrade failed: {head}");
    ws.write_all(&masked_text_frame("hello")).await.unwrap();
    assert_eq!(read_ws_text(&mut ws).await, "echo:hello");

    let started = Instant::now();
    runtime.signal_shutdown();
    runtime.join().await.unwrap();
    eprintln!(
        "runtime.join after signal returned in {:?}",
        started.elapsed()
    );
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    assert_port_released(([127, 0, 0, 1], transparent_port).into());

    // The old WebSocket forwarding task must be aborted with the dedicated
    // runtime; the client must see EOF/reset, never an echo frame.
    let write_result = ws.write_all(&masked_text_frame("after-shutdown")).await;
    if write_result.is_ok() {
        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(2), ws.read(&mut byte)).await;
        match read {
            Ok(Ok(0)) | Ok(Err(_)) => {}
            Ok(Ok(bytes)) => panic!("WebSocket echoed {bytes} byte(s) after shutdown"),
            Err(_) => panic!("WebSocket stayed open after runtime.shutdown"),
        }
    }

    drop(ws);
    ws_upstream.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drop_closes_active_websocket_tunnel_and_releases_ports() {
    let env = TempEnv::new("drop-ws");
    let engine = open_engine(&env);
    let proxy_port = reserve_port();
    let transparent_port = reserve_port();
    let runtime = start_runtime(&env, engine.clone(), proxy_port, transparent_port).await;
    let proxy_addr = runtime.proxy_addr();
    let (ws_addr, ws_upstream) = spawn_ws_upstream().await;
    let mut ws = TcpStream::connect(proxy_addr).await.unwrap();
    let upgrade = format!(
        "GET http://{ws_addr}/ws HTTP/1.1\r\nHost: {ws_addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
    );
    ws.write_all(upgrade.as_bytes()).await.unwrap();
    let head = read_http_head(&mut ws).await;
    assert!(head.starts_with("HTTP/1.1 101"), "upgrade failed: {head}");
    ws.write_all(&masked_text_frame("hello")).await.unwrap();
    assert_eq!(read_ws_text(&mut ws).await, "echo:hello");

    drop(runtime);
    assert_eq!(engine.query(Query::Sources).unwrap_err(), CoreError::Closed);
    assert_port_released(([127, 0, 0, 1], proxy_port).into());
    assert_port_released(([127, 0, 0, 1], transparent_port).into());

    let write_result = ws.write_all(&masked_text_frame("after-drop")).await;
    if write_result.is_ok() {
        let mut byte = [0u8; 1];
        let read = tokio::time::timeout(Duration::from_secs(2), ws.read(&mut byte)).await;
        match read {
            Ok(Ok(0)) | Ok(Err(_)) => {}
            Ok(Ok(bytes)) => panic!("WebSocket forwarded {bytes} byte(s) after runtime Drop"),
            Err(_) => panic!("WebSocket stayed open after runtime Drop"),
        }
    }
    drop(ws);
    ws_upstream.abort();
}
