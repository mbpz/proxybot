//! MIN-92 real-process Lite checks for the shared Lite/Desktop profile.

use proxybot_engine::runtime::ca::{certificate_fingerprint_sha256, load_or_create};
use proxybot_engine::{
    Engine, EngineConfig, ProfileCapability, ProfileClient, ProfileLease, ProfileMetadata,
    ProfilePorts,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);
static TEST_SERIAL: Mutex<()> = Mutex::new(());

fn serial_test_guard() -> MutexGuard<'static, ()> {
    TEST_SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_proxybot")
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "proxybot-min92-cli-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Clone, Copy, Debug)]
struct Ports {
    proxy: u16,
    transparent: u16,
    web: u16,
    ca: u16,
}

impl Ports {
    fn new() -> Self {
        static ALLOCATED: OnceLock<Mutex<HashSet<u16>>> = OnceLock::new();
        let mut allocated = ALLOCATED
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut listeners = Vec::new();
        while listeners.len() < 4 {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            if allocated.contains(&port)
                || listeners
                    .iter()
                    .any(|held: &TcpListener| held.local_addr().unwrap().port() == port)
            {
                drop(listener);
                continue;
            }
            listeners.push(listener);
        }
        let chosen: Vec<u16> = listeners
            .iter()
            .map(|listener| listener.local_addr().unwrap().port())
            .collect();
        drop(listeners);
        for port in &chosen {
            assert!(allocated.insert(*port));
        }
        Self {
            proxy: chosen[0],
            transparent: chosen[1],
            web: chosen[2],
            ca: chosen[3],
        }
    }

    fn args(&self) -> Vec<String> {
        vec![
            "--proxy-port".into(),
            self.proxy.to_string(),
            "--transparent-port".into(),
            self.transparent.to_string(),
            "--web-port".into(),
            self.web.to_string(),
            "--ca-port".into(),
            self.ca.to_string(),
        ]
    }
}

fn base_command() -> Command {
    let mut command = Command::new(binary());
    command
        .arg("start")
        .arg("--no-open")
        .arg("--lan-ip")
        .arg("127.0.0.1")
        .env_remove("PROXYBOT_TRANSPARENT_BIND")
        .env_remove("PROXYBOT_DATA_DIR")
        .env_remove("PB2_DATA_DIR")
        .stdin(Stdio::null());
    command
}

fn http_ready(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(150)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    if stream
        .write_all(b"GET /api/setup HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 64];
    match stream.read(&mut buf) {
        Ok(len) if len > 0 => {
            let text = String::from_utf8_lossy(&buf[..len]);
            text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200")
        }
        _ => false,
    }
}

fn read_discovery(data_dir: &Path) -> Value {
    let raw = fs::read_to_string(data_dir.join("profile.json")).expect("profile.json exists");
    serde_json::from_str(&raw).expect("profile.json is valid JSON")
}

struct Server {
    child: Child,
    ports: Ports,
    stdout_path: PathBuf,
    stderr_path: PathBuf,
    exited: bool,
}

impl Server {
    fn spawn(data_dir: &Path, ports: Ports, extra_env: &[(&str, &Path)]) -> Self {
        let stdout_path = data_dir.join(format!(
            ".min92-stdout-{}-{}.log",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let stderr_path = data_dir.join(format!(
            ".min92-stderr-{}-{}.log",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let stdout = File::create(&stdout_path).unwrap();
        let stderr = File::create(&stderr_path).unwrap();
        let mut command = base_command();
        command
            .arg("--data-dir")
            .arg(data_dir)
            .args(ports.args())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr));
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let child = command.spawn().expect("spawn proxybot");
        Self {
            child,
            ports,
            stdout_path,
            stderr_path,
            exited: false,
        }
    }

    fn wait_ready(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.exited = true;
                panic!(
                    "proxybot exited before readiness: {status}\nstdout:\n{}\nstderr:\n{}",
                    self.stdout_text(),
                    self.stderr_text()
                );
            }
            if http_ready(self.ports.web) {
                return;
            }
            if Instant::now() >= deadline {
                panic!(
                    "proxybot web UI did not become ready\nstderr:\n{}",
                    self.stderr_text()
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stdout_text(&self) -> String {
        fs::read_to_string(&self.stdout_path).unwrap_or_default()
    }

    fn stderr_text(&self) -> String {
        fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    fn kill(&mut self) {
        if self.exited {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.exited = true;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_file(&self.stdout_path);
        let _ = fs::remove_file(&self.stderr_path);
    }
}

fn run_to_exit(data_dir: &Path, ports: Ports) -> (ExitStatus, String, String) {
    let stdout_path = data_dir.join(format!(
        ".min92-run-stdout-{}-{}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let stderr_path = data_dir.join(format!(
        ".min92-run-stderr-{}-{}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let stdout = File::create(&stdout_path).unwrap();
    let stderr = File::create(&stderr_path).unwrap();
    let mut child = base_command()
        .arg("--data-dir")
        .arg(data_dir)
        .args(ports.args())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn proxybot");
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("proxybot did not exit within timeout");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let stdout_text = fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr_text = fs::read_to_string(&stderr_path).unwrap_or_default();
    let _ = fs::remove_file(&stdout_path);
    let _ = fs::remove_file(&stderr_path);
    (status, stdout_text, stderr_text)
}

#[test]
fn lite_creates_shared_v2_profile_reports_ca_and_restart_reuses_ca_history_rules() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("create-restart");
    let first_ports = Ports::new();
    let mut server = Server::spawn(&dir.path, first_ports, &[]);
    server.wait_ready(Duration::from_secs(20));
    let discovery = read_discovery(&dir.path);
    assert_eq!(discovery["discovery_version"], 2);
    assert_eq!(discovery["client"], "lite");
    assert_eq!(discovery["ports"]["web"], first_ports.web);
    let fingerprint = discovery["ca_fingerprint_sha256"]
        .as_str()
        .expect("Lite publishes public CA fingerprint")
        .to_string();
    let ca = load_or_create(&dir.path).unwrap();
    assert_eq!(ca.fingerprint_sha256().unwrap(), fingerprint);
    assert_eq!(
        certificate_fingerprint_sha256(&fs::read_to_string(dir.path.join("ca.pem")).unwrap())
            .unwrap(),
        fingerprint
    );
    assert!(!fs::read_to_string(dir.path.join("profile.json"))
        .unwrap()
        .contains("PRIVATE KEY"));
    assert!(
        server
            .stdout_text()
            .contains(&format!("CA SHA-256      {fingerprint}")),
        "Lite CLI must report CA fingerprint:\n{}",
        server.stdout_text()
    );
    assert!(
        server
            .stdout_text()
            .contains(&dir.path.display().to_string()),
        "Lite CLI must report profile path:\n{}",
        server.stdout_text()
    );
    let ca_pem_before = fs::read(dir.path.join("ca.pem")).unwrap();
    let ca_key_before = fs::read(dir.path.join("ca.key")).unwrap();
    let rules_path = dir.path.join("rules").join("apps.yaml");
    let custom_rules = "apps:\n  - app: Shared\n    domains:\n      - shared.test\n";
    fs::write(&rules_path, custom_rules).unwrap();
    server.kill();
    // Crash recovery: stale discovery remains but the OS lock is released.
    assert!(dir.path.join("profile.json").exists());

    // Seed history through the shared engine while no server owns the profile.
    let lease = std::sync::Arc::new(ProfileLease::acquire(&dir.path).unwrap());
    let engine = Engine::open_with_profile(
        &dir.path.join("history.sqlite"),
        EngineConfig::new("min92-cli-seed"),
        lease.clone(),
    )
    .unwrap();
    engine
        .record_request(&proxybot_engine::store::Captured {
            ts_ms: 1_000,
            client_ip: Some("127.0.0.1".into()),
            source_type: "local_proxy".into(),
            peer_ip: None,
            device_id: None,
            connection_id: None,
            identity_source: "unknown".into(),
            confidence: "unknown".into(),
            scheme: "http".into(),
            method: "GET".into(),
            host: "shared.test".into(),
            path: "/shared/history".into(),
            status: Some(200),
            duration_ms: Some(5),
            app: None,
            app_source: None,
            req_headers: Vec::new(),
            req_body: None,
            req_truncated: false,
            req_body_state: "complete".into(),
            resp_headers: Vec::new(),
            resp_body: None,
            resp_truncated: false,
            content_type: None,
            error: None,
        })
        .unwrap();
    engine.shutdown().unwrap();
    engine.join().unwrap();
    drop(engine);
    drop(lease);

    let second_ports = Ports::new();
    let mut server = Server::spawn(&dir.path, second_ports, &[]);
    server.wait_ready(Duration::from_secs(20));
    let second = read_discovery(&dir.path);
    assert_eq!(second["ca_fingerprint_sha256"], fingerprint);
    assert_eq!(second["profile_hash"], discovery["profile_hash"]);
    assert_ne!(second["instance_id"], discovery["instance_id"]);
    assert_eq!(fs::read(dir.path.join("ca.pem")).unwrap(), ca_pem_before);
    assert_eq!(fs::read(dir.path.join("ca.key")).unwrap(), ca_key_before);
    assert_eq!(fs::read_to_string(&rules_path).unwrap(), custom_rules);
    server.kill();
    drop(server);

    // The shared history row written while stopped is still present.
    let lease = ProfileLease::acquire(&dir.path).unwrap();
    let engine = Engine::open_with_profile(
        &dir.path.join("history.sqlite"),
        EngineConfig::new("min92-cli-verify"),
        std::sync::Arc::new(lease),
    )
    .unwrap();
    let proxybot_core::QueryResponse::Requests(page) = engine
        .query(proxybot_core::Query::ListRequests {
            filter: proxybot_core::ListFilter::default(),
            limit: 200,
            cursor: None,
        })
        .unwrap()
    else {
        panic!("expected requests page");
    };
    assert!(page.items.iter().any(|item| item.path == "/shared/history"));
    engine.shutdown().unwrap();
    engine.join().unwrap();
}

#[test]
fn concurrent_lite_start_against_desktop_owner_is_non_destructive_and_reports_desktop() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("desktop-owner");
    let ca = load_or_create(&dir.path).unwrap();
    let fingerprint = ca.fingerprint_sha256().unwrap();
    let lease = ProfileLease::acquire(&dir.path).unwrap();
    let metadata = ProfileMetadata::for_lease(
        &lease,
        "min92-desktop-owner",
        proxybot_engine::CURRENT_SCHEMA,
        [
            ProfileCapability::Proxy,
            ProfileCapability::Transparent,
            ProfileCapability::TlsMitm,
        ],
        ProfilePorts {
            proxy: 8088,
            transparent: 8089,
            web: 0,
            ca: 0,
        },
        "",
    )
    .with_client(ProfileClient::Desktop)
    .with_ca_fingerprint(fingerprint.clone());
    lease.publish(metadata).unwrap();
    let discovery_before = fs::read(dir.path.join("profile.json")).unwrap();
    let ca_before = fs::read(dir.path.join("ca.pem")).unwrap();
    let key_before = fs::read(dir.path.join("ca.key")).unwrap();
    let ports = Ports::new();
    let (status, _stdout, stderr) = run_to_exit(&dir.path, ports);
    assert!(!status.success());
    assert!(stderr.contains("already in use"), "{stderr}");
    assert!(stderr.contains("ProxyBot Desktop"), "{stderr}");
    assert!(!stderr.contains("Existing Lite UI"), "{stderr}");
    assert!(stderr.contains("PB2_DATA_DIR"), "{stderr}");
    assert_eq!(
        fs::read(dir.path.join("profile.json")).unwrap(),
        discovery_before
    );
    assert_eq!(fs::read(dir.path.join("ca.pem")).unwrap(), ca_before);
    assert_eq!(fs::read(dir.path.join("ca.key")).unwrap(), key_before);
    assert!(!dir.path.join("history.sqlite").exists());
    for port in [ports.proxy, ports.transparent, ports.web, ports.ca] {
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }
    drop(lease);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn default_shared_profile_warns_honestly_about_legacy_dir_without_import_or_overwrite() {
    let _serial = serial_test_guard();
    let root = TempDir::new("legacy-default");
    let home = root.path.join("home");
    let local_app_data = root.path.join("local-app-data");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&local_app_data).unwrap();
    let legacy = home.join(".proxybot");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(legacy.join("ca.key"), "LEGACY-CA-KEY").unwrap();
    fs::write(legacy.join("ca.pem"), "LEGACY-CA-PEM").unwrap();
    let legacy_key_before = fs::read(legacy.join("ca.key")).unwrap();

    let ports = Ports::new();
    let mut command = base_command();
    command
        .args(ports.args())
        .env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("LOCALAPPDATA", &local_app_data)
        .env("APPDATA", root.path.join("app-data"));
    let stdout_path = root.path.join("stdout.log");
    let stderr_path = root.path.join("stderr.log");
    let stdout = File::create(&stdout_path).unwrap();
    let stderr = File::create(&stderr_path).unwrap();
    let mut child = command
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn proxybot with default shared profile");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            panic!(
                "proxybot exited before readiness: {status}\nstderr:\n{}",
                fs::read_to_string(&stderr_path).unwrap_or_default()
            );
        }
        if http_ready(ports.web) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "proxybot did not become ready with default profile\nstderr:\n{}",
            fs::read_to_string(&stderr_path).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let stderr_text = fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        stderr_text.contains("legacy ProxyBot profile data found"),
        "{stderr_text}"
    );
    assert!(stderr_text.contains("not imported"), "{stderr_text}");
    let active = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/ProxyBot")
    } else {
        local_app_data.join("ProxyBot")
    };
    assert!(
        active.join("profile.json").exists(),
        "default shared profile not created at {}",
        active.display()
    );
    let active_ca = load_or_create(&active).unwrap();
    assert_ne!(active_ca.cert_pem, "LEGACY-CA-PEM");
    assert_eq!(fs::read(legacy.join("ca.key")).unwrap(), legacy_key_before);
    assert_eq!(fs::read(legacy.join("ca.pem")).unwrap(), b"LEGACY-CA-PEM");
    let _ = child.kill();
    let _ = child.wait();
}
