//! MIN-65: real engine public CA page lifecycle, public-only content and
//! listener release/restart/failure contracts.

use proxybot_engine::{
    CaptureRuntime, CaptureSink, Engine, EngineConfig, EngineControl, NoHandoff, Rules,
    RuntimeConfig,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::RwLock;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempEnv {
    dir: PathBuf,
}

impl TempEnv {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-min65-ca-{name}-{}-{}",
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

fn open_engine(env: &TempEnv) -> Arc<Engine> {
    Arc::new(
        Engine::open_with_config(
            &env.db_path(),
            EngineConfig::new("2.2.0").with_request_capacity(32),
        )
        .unwrap(),
    )
}

async fn start_runtime(
    env: &TempEnv,
    engine: Arc<Engine>,
    ca_page_bind: SocketAddr,
) -> CaptureRuntime<NoHandoff> {
    let proxy_port = reserve_port();
    let mut transparent_port = reserve_port();
    while transparent_port == proxy_port {
        transparent_port = reserve_port();
    }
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
    .with_join_timeout(Duration::from_secs(2))
    .with_ca_page_bind(ca_page_bind);
    CaptureRuntime::start(config).await.unwrap()
}

async fn http_get(addr: SocketAddr, path: &str) -> Vec<u8> {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    response
}

fn split(response: &[u8]) -> (String, Vec<u8>) {
    let boundary = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("HTTP response has headers");
    (
        String::from_utf8_lossy(&response[..boundary]).into_owned(),
        response[boundary + 4..].to_vec(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_ca_page_serves_only_public_cert_and_releases_port_across_restart() {
    let env = TempEnv::new("lifecycle");
    let engine = open_engine(&env);
    let mut runtime = start_runtime(&env, engine, ([127, 0, 0, 1], 0).into()).await;
    let ca_addr = runtime
        .ca_page_addr()
        .expect("CA page must report the actual bound address");
    assert_ne!(ca_addr.port(), 0);
    let cert_pem = runtime.ca_cert_pem().to_string();
    assert!(cert_pem.contains("BEGIN CERTIFICATE"));

    let (headers, body) = split(&http_get(ca_addr, "/").await);
    assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("href=\"/ca.crt\""));
    assert!(text.contains("手动安装"));
    assert!(text.contains("更多安全设置"));
    assert!(text.contains("MIUI 旧代理缓存"));
    assert!(text.contains("IP 设置 → 静态"));
    assert!(text.contains("HTTP 代理=关闭、VPN=关闭"));
    assert!(text.contains("绝不会提供 ca.key"));
    assert!(!text.contains("PRIVATE KEY"));

    let (headers, body) = split(&http_get(ca_addr, "/ca.crt").await);
    assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(headers.contains("application/x-x509-ca-cert"));
    assert!(headers.contains("attachment; filename=\"proxybot-ca.crt\""));
    assert_eq!(String::from_utf8_lossy(&body), cert_pem);
    assert!(!String::from_utf8_lossy(&body).contains("PRIVATE KEY"));

    for path in [
        "/ca.key",
        "/wireguard/peers.json",
        "/gateway-handoff.json",
        "/../ca.pem",
        "/anything-else",
    ] {
        let (headers, body) = split(&http_get(ca_addr, path).await);
        assert!(
            headers.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "{path}: {headers}"
        );
        assert!(!String::from_utf8_lossy(&body).contains("BEGIN CERTIFICATE"));
    }

    runtime.shutdown().await.unwrap();
    drop(runtime);
    assert!(
        std::net::TcpListener::bind(ca_addr).is_ok(),
        "CA page port must be released after runtime shutdown"
    );

    let engine = open_engine(&env);
    let mut restarted = start_runtime(&env, engine, ca_addr).await;
    assert_eq!(restarted.ca_page_addr(), Some(ca_addr));
    let (headers, body) = split(&http_get(ca_addr, "/ca.crt").await);
    assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"));
    assert_eq!(String::from_utf8_lossy(&body), cert_pem);
    restarted.shutdown().await.unwrap();
    drop(restarted);
    assert!(
        std::net::TcpListener::bind(ca_addr).is_ok(),
        "CA page port must be released after restarted runtime shutdown"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_ca_page_bind_is_unavailable_not_a_fake_url_and_runtime_still_stops() {
    let env = TempEnv::new("bind-failure");
    let blocker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let blocked = blocker.local_addr().unwrap();
    let engine = open_engine(&env);
    let mut runtime = start_runtime(&env, engine, blocked).await;
    assert_eq!(
        runtime.ca_page_addr(),
        None,
        "failed bind must not report a bound CA page"
    );
    assert_ne!(runtime.proxy_addr().port(), 0);
    runtime.shutdown().await.unwrap();
    drop(runtime);
    assert!(std::net::TcpListener::bind("127.0.0.1:0").is_ok());
    drop(blocker);
}
