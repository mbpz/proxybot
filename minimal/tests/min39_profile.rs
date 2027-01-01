//! MIN-39 real independent-process profile lifecycle tests.
//!
//! Each test spawns the real `proxybot` binary (no in-process shortcuts) to
//! prove OS-lock double-start rejection, parallel profiles, SIGKILL/crash
//! recovery, port-occupied no-partial-init, graceful restart, discovery path
//! security/validation and pre-write incompatible-schema rejection.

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
/// Tests spawn real local listeners and must never overlap with another test
/// that allocated/probed ports (even under default parallel `cargo test`).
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
            "proxybot-min39-cli-{label}-{}-{}",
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
    /// Reliable exclusive allocation for this test process: keep the probing
    /// listeners bound until all four ports are chosen, and never hand out a
    /// port that any earlier test in this process already reserved. Combined
    /// with `serial_test_guard`, parallel `cargo test` cannot collide even when
    /// :0 allocation is rapidly reused by the OS.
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
            assert!(allocated.insert(*port), "duplicate port allocated: {port}");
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

fn start_command(data_dir: &Path, ports: Ports) -> Command {
    let mut command = Command::new(binary());
    command
        .arg("start")
        .arg("--no-open")
        .arg("--lan-ip")
        .arg("127.0.0.1")
        .arg("--data-dir")
        .arg(data_dir)
        .args(ports.args())
        .env_remove("PROXYBOT_TRANSPARENT_BIND")
        .env_remove("PROXYBOT_DATA_DIR")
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

struct Server {
    child: Child,
    ports: Ports,
    stderr_path: PathBuf,
    exited: bool,
}

impl Server {
    fn spawn(data_dir: &Path, ports: Ports) -> Self {
        let stderr_path = data_dir.join(format!(
            ".min39-stderr-{}-{}.log",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let stderr = File::create(&stderr_path).unwrap();
        let stdout_path = data_dir.join(".min39-stdout.log");
        let stdout = File::create(&stdout_path).unwrap();
        let child = start_command(data_dir, ports)
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn proxybot");
        Self {
            child,
            ports,
            stderr_path,
            exited: false,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn wait_ready(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.exited = true;
                panic!(
                    "proxybot exited before readiness: {status}\nstderr:\n{}",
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

    fn stderr_text(&self) -> String {
        fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                self.exited = true;
                return status;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                self.exited = true;
                panic!("proxybot did not exit in time");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn kill(&mut self) {
        if self.exited {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.exited = true;
    }

    #[cfg(unix)]
    fn interrupt_gracefully(&mut self, timeout: Duration) -> ExitStatus {
        let kill_status = Command::new("kill")
            .arg("-INT")
            .arg(self.child.id().to_string())
            .status()
            .expect("run kill -INT");
        assert!(kill_status.success(), "kill -INT failed");
        self.wait_exit(timeout)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_file(&self.stderr_path);
    }
}

fn run_to_exit(data_dir: &Path, ports: Ports, timeout: Duration) -> (ExitStatus, String, String) {
    let stderr_path = data_dir.join(format!(
        ".min39-run-stderr-{}-{}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let stdout_path = data_dir.join(format!(
        ".min39-run-stdout-{}-{}.log",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let stderr = File::create(&stderr_path).unwrap();
    let stdout = File::create(&stdout_path).unwrap();
    let mut child = start_command(data_dir, ports)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn proxybot");
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "proxybot did not exit within {timeout:?}\nstderr:\n{}",
                fs::read_to_string(&stderr_path).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let stderr_text = fs::read_to_string(&stderr_path).unwrap_or_default();
    let stdout_text = fs::read_to_string(&stdout_path).unwrap_or_default();
    let _ = fs::remove_file(&stderr_path);
    let _ = fs::remove_file(&stdout_path);
    (status, stdout_text, stderr_text)
}

fn read_discovery(data_dir: &Path) -> Value {
    let raw = fs::read_to_string(data_dir.join("profile.json")).expect("profile.json exists");
    serde_json::from_str(&raw).expect("profile.json is valid JSON")
}

#[cfg(unix)]
fn wait_ports_free(ports: Ports, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        let ok = [
            (ports.proxy, "0.0.0.0"),
            (ports.transparent, "127.0.0.1"),
            (ports.web, "127.0.0.1"),
            (ports.ca, "0.0.0.0"),
        ]
        .into_iter()
        .all(|(port, host)| TcpListener::bind((host, port)).map(drop).is_ok());
        if ok {
            return;
        }
        if Instant::now() >= deadline {
            panic!("ports did not become free: {ports:?}");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn assert_no_partial_init(data_dir: &Path) {
    for path in [
        data_dir.join("history.sqlite"),
        data_dir.join("ca.pem"),
        data_dir.join("ca.key"),
        data_dir.join("profile.json"),
        data_dir.join("rules").join("apps.yaml"),
        data_dir.join("rules").join("passthrough.txt"),
    ] {
        assert!(!path.exists(), "unexpected side effect: {}", path.display());
    }
}

fn assert_no_database_ca_or_rules(data_dir: &Path) {
    for path in [
        data_dir.join("history.sqlite"),
        data_dir.join("ca.pem"),
        data_dir.join("ca.key"),
        data_dir.join("rules").join("apps.yaml"),
        data_dir.join("rules").join("passthrough.txt"),
    ] {
        assert!(!path.exists(), "unexpected side effect: {}", path.display());
    }
}

#[test]
fn double_start_same_profile_fails_before_side_effects_and_different_profiles_run_parallel() {
    let _serial = serial_test_guard();
    let first_dir = TempDir::new("double-first");
    let second_dir = TempDir::new("double-second");
    let first_ports = Ports::new();
    let ignored_ports = Ports::new();
    let second_ports = Ports::new();

    let mut first = Server::spawn(&first_dir.path, first_ports);
    first.wait_ready(Duration::from_secs(20));
    let discovery_before = read_discovery(&first_dir.path);
    assert_eq!(discovery_before["pid"], first.pid());
    assert_eq!(
        discovery_before["ui_url"],
        format!("http://127.0.0.1:{}", first_ports.web)
    );
    assert_eq!(discovery_before["schema"]["generation"], 1);
    assert!(discovery_before["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|capability| capability == "proxy"));
    assert!(!fs::read_to_string(first_dir.path.join("profile.json"))
        .unwrap()
        .contains("PRIVATE KEY"));
    let ca_before = fs::read(first_dir.path.join("ca.pem")).unwrap();
    let ca_key_before = fs::read(first_dir.path.join("ca.key")).unwrap();
    let db_before = fs::read(first_dir.path.join("history.sqlite")).unwrap();
    let discovery_raw_before = fs::read(first_dir.path.join("profile.json")).unwrap();
    let rules_before = fs::read(first_dir.path.join("rules").join("apps.yaml")).unwrap();

    let (status, _stdout, stderr) =
        run_to_exit(&first_dir.path, ignored_ports, Duration::from_secs(15));
    assert!(!status.success(), "second instance must fail: {stderr}");
    assert!(stderr.contains("already in use"), "{stderr}");
    let expected_version = format!("ProxyBot Lite {}", env!("CARGO_PKG_VERSION"));
    assert!(stderr.contains(&expected_version), "{stderr}");
    assert!(
        stderr.contains(&format!("http://127.0.0.1:{}", first_ports.web)),
        "{stderr}"
    );
    assert!(stderr.contains("--data-dir"), "{stderr}");
    assert!(
        stderr.contains("existing Lite UI") || stderr.contains("Existing Lite UI"),
        "{stderr}"
    );
    assert!(!stderr.contains("panicked"), "{stderr}");

    // No partial initialization or modification of the running profile.
    assert_eq!(fs::read(first_dir.path.join("ca.pem")).unwrap(), ca_before);
    assert_eq!(
        fs::read(first_dir.path.join("ca.key")).unwrap(),
        ca_key_before
    );
    assert_eq!(
        fs::read(first_dir.path.join("rules").join("apps.yaml")).unwrap(),
        rules_before
    );
    assert_eq!(
        fs::read(first_dir.path.join("profile.json")).unwrap(),
        discovery_raw_before
    );
    assert_eq!(
        fs::read(first_dir.path.join("history.sqlite")).unwrap(),
        db_before
    );
    // The second invocation used distinct free ports; none may remain bound.
    for port in [
        ignored_ports.proxy,
        ignored_ports.transparent,
        ignored_ports.web,
        ignored_ports.ca,
    ] {
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }
    assert!(
        http_ready(first_ports.web),
        "first instance must remain healthy"
    );

    // A different profile has an independent lock/discovery and can run in parallel.
    let mut second = Server::spawn(&second_dir.path, second_ports);
    second.wait_ready(Duration::from_secs(20));
    let discovery_two = read_discovery(&second_dir.path);
    assert_ne!(
        discovery_two["profile_hash"],
        discovery_before["profile_hash"]
    );
    assert_ne!(
        discovery_two["instance_id"],
        discovery_before["instance_id"]
    );
    assert_ne!(discovery_two["pid"], discovery_before["pid"]);
    assert!(http_ready(first_ports.web));
    assert!(http_ready(second_ports.web));

    second.kill();
    first.kill();
}

#[test]
fn sigkill_releases_os_lock_and_next_start_recovers_stale_discovery() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("sigkill");
    let ports = Ports::new();
    let mut first = Server::spawn(&dir.path, ports);
    first.wait_ready(Duration::from_secs(20));
    let old_discovery = read_discovery(&dir.path);
    let old_instance = old_discovery["instance_id"].as_str().unwrap().to_string();
    let old_pid = first.pid();
    let ca_before = fs::read(dir.path.join("ca.pem")).unwrap();
    let ca_key_before = fs::read(dir.path.join("ca.key")).unwrap();

    // Hard kill: no Drop/cleanup runs; OS releases the advisory lock and the
    // discovery file remains stale on disk.
    first.kill();
    assert!(
        dir.path.join("profile.json").exists(),
        "SIGKILL leaves stale metadata"
    );

    // Reuse the same profile with fresh ports so the test proves OS-lock
    // recovery without depending on OS TIME_WAIT reuse behavior.
    let second_ports = Ports::new();
    let mut second = Server::spawn(&dir.path, second_ports);
    second.wait_ready(Duration::from_secs(20));
    let new_discovery = read_discovery(&dir.path);
    assert_ne!(new_discovery["instance_id"].as_str().unwrap(), old_instance);
    assert_eq!(new_discovery["pid"], second.pid());
    assert_ne!(second.pid(), old_pid);
    assert_eq!(new_discovery["profile_hash"], old_discovery["profile_hash"]);
    assert_eq!(fs::read(dir.path.join("ca.pem")).unwrap(), ca_before);
    assert_eq!(fs::read(dir.path.join("ca.key")).unwrap(), ca_key_before);

    second.kill();
}

#[cfg(unix)]
#[test]
fn graceful_exit_removes_discovery_and_profile_restarts_cleanly() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("graceful");
    let ports = Ports::new();
    let mut first = Server::spawn(&dir.path, ports);
    first.wait_ready(Duration::from_secs(20));
    let old_discovery = read_discovery(&dir.path);
    let old_instance = old_discovery["instance_id"].as_str().unwrap().to_string();
    let status = first.interrupt_gracefully(Duration::from_secs(15));
    assert!(
        status.success(),
        "graceful ctrl-c must exit success: {status}"
    );
    assert!(
        !dir.path.join("profile.json").exists(),
        "graceful shutdown after runtime stop removes discovery metadata"
    );
    wait_ports_free(ports, Duration::from_secs(5));

    let mut second = Server::spawn(&dir.path, ports);
    second.wait_ready(Duration::from_secs(20));
    let new_discovery = read_discovery(&dir.path);
    assert_ne!(new_discovery["instance_id"].as_str().unwrap(), old_instance);
    assert_eq!(new_discovery["ui_url"], old_discovery["ui_url"]);
    let status = second.interrupt_gracefully(Duration::from_secs(15));
    assert!(status.success(), "second graceful exit failed: {status}");
    wait_ports_free(ports, Duration::from_secs(5));
}

#[test]
fn occupied_port_fails_without_partial_database_ca_rules_or_discovery() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("port-occupied");
    let ports = Ports::new();
    let blocker = TcpListener::bind(("0.0.0.0", ports.proxy)).unwrap();
    let (status, _stdout, stderr) = run_to_exit(&dir.path, ports, Duration::from_secs(15));
    assert!(!status.success(), "occupied port must fail");
    assert!(stderr.contains("already in use"), "{stderr}");
    assert_no_partial_init(&dir.path);
    // Lock file is allowed to persist, but the OS lock must have been released.
    drop(blocker);

    let mut server = Server::spawn(&dir.path, ports);
    server.wait_ready(Duration::from_secs(20));
    assert!(read_discovery(&dir.path)["pid"] == server.pid());
    server.kill();
}

#[test]
fn concurrent_same_profile_launches_have_exactly_one_owner() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("race");
    let ports_a = Ports::new();
    let ports_b = Ports::new();
    let mut a = Server::spawn(&dir.path, ports_a);
    let mut b = Server::spawn(&dir.path, ports_b);
    let deadline = Instant::now() + Duration::from_secs(20);
    let winner = loop {
        if let Some(status) = a.child.try_wait().unwrap() {
            a.exited = true;
            if status.success() {
                panic!("start process must not exit successfully without ctrl-c");
            }
        }
        if let Some(status) = b.child.try_wait().unwrap() {
            b.exited = true;
            if status.success() {
                panic!("start process must not exit successfully without ctrl-c");
            }
        }
        if !a.exited && http_ready(a.ports.web) {
            break 0;
        }
        if !b.exited && http_ready(b.ports.web) {
            break 1;
        }
        if a.exited && b.exited {
            panic!(
                "exactly one launch must win the profile lock\nA stderr:\n{}\nB stderr:\n{}",
                a.stderr_text(),
                b.stderr_text()
            );
        }
        assert!(
            Instant::now() < deadline,
            "no winner within timeout\nA stderr:\n{}\nB stderr:\n{}",
            a.stderr_text(),
            b.stderr_text()
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    let (mut winner, mut loser) = if winner == 0 { (a, b) } else { (b, a) };
    let loser_status = loser.wait_exit(Duration::from_secs(10));
    assert!(
        !loser_status.success(),
        "losing concurrent launch must fail"
    );
    let loser_stderr = loser.stderr_text();
    assert!(loser_stderr.contains("already in use"), "{loser_stderr}");
    // In a tight simultaneous launch the winner may not have published its
    // metadata yet; it must then fail closed with generic busy guidance rather
    // than sleep/retry or steal the lock/port.
    let expected_name = format!("ProxyBot {}", env!("CARGO_PKG_VERSION"));
    assert!(
        loser_stderr.contains(&expected_name) || loser_stderr.contains("not published yet"),
        "{loser_stderr}"
    );
    let discovery = read_discovery(&dir.path);
    assert_eq!(discovery["pid"], winner.pid());
    assert!(
        !http_ready(loser.ports.web),
        "loser must not expose a web UI"
    );
    winner.kill();
}

#[cfg(unix)]
#[test]
fn corrupt_discovery_is_recovered_while_symlink_and_insecure_permissions_fail_closed() {
    let _serial = serial_test_guard();
    use std::os::unix::fs::{symlink, PermissionsExt};

    // Corrupt, safely-permissioned stale file is recovered on lock acquisition.
    let corrupt_dir = TempDir::new("corrupt-recover");
    fs::write(corrupt_dir.path.join("profile.json"), b"{broken json").unwrap();
    fs::set_permissions(
        corrupt_dir.path.join("profile.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let corrupt_ports = Ports::new();
    let mut server = Server::spawn(&corrupt_dir.path, corrupt_ports);
    server.wait_ready(Duration::from_secs(20));
    assert!(read_discovery(&corrupt_dir.path)["pid"] == server.pid());
    server.kill();

    // Symlink is never followed and prevents startup before DB/CA/ports.
    let symlink_dir = TempDir::new("symlink");
    let target = symlink_dir.path.join("target.txt");
    fs::write(&target, b"DO NOT FOLLOW OR OVERWRITE").unwrap();
    symlink(&target, symlink_dir.path.join("profile.json")).unwrap();
    let symlink_ports = Ports::new();
    let (status, _stdout, stderr) =
        run_to_exit(&symlink_dir.path, symlink_ports, Duration::from_secs(15));
    assert!(!status.success(), "symlink discovery must fail closed");
    assert!(
        stderr.contains("unsafe profile discovery") && stderr.contains("symbolic link"),
        "{stderr}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"DO NOT FOLLOW OR OVERWRITE");
    assert!(fs::symlink_metadata(symlink_dir.path.join("profile.json"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_no_database_ca_or_rules(&symlink_dir.path);
    for port in [
        symlink_ports.proxy,
        symlink_ports.transparent,
        symlink_ports.web,
        symlink_ports.ca,
    ] {
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }

    // Over-permissive file permissions are rejected (even for valid content).
    let perm_dir = TempDir::new("permissions");
    fs::write(perm_dir.path.join("profile.json"), b"{}").unwrap();
    fs::set_permissions(
        perm_dir.path.join("profile.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    let perm_ports = Ports::new();
    let (status, _stdout, stderr) =
        run_to_exit(&perm_dir.path, perm_ports, Duration::from_secs(15));
    assert!(
        !status.success(),
        "insecure discovery permissions must fail closed"
    );
    assert!(stderr.contains("insecure file permissions"), "{stderr}");
    assert_no_database_ca_or_rules(&perm_dir.path);
    for port in [
        perm_ports.proxy,
        perm_ports.transparent,
        perm_ports.web,
        perm_ports.ca,
    ] {
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }
    // Fixing permissions allows the safe stale file to be recovered/replaced.
    fs::set_permissions(
        perm_dir.path.join("profile.json"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let mut recovered = Server::spawn(&perm_dir.path, perm_ports);
    recovered.wait_ready(Duration::from_secs(20));
    assert!(read_discovery(&perm_dir.path)["pid"] == recovered.pid());
    recovered.kill();
    wait_ports_free(perm_ports, Duration::from_secs(5));
}

#[test]
fn forged_busy_discovery_is_untrusted_and_does_not_leak_unverified_fields() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("forged-busy");
    let ports = Ports::new();
    let mut first = Server::spawn(&dir.path, ports);
    first.wait_ready(Duration::from_secs(20));
    let mut forged = read_discovery(&dir.path);
    forged["app_version"] = Value::String("9.9.9-forged".into());
    forged["ui_url"] = Value::String("http://127.0.0.1:1".into());
    forged
        .as_object_mut()
        .unwrap()
        .insert("token".into(), Value::String("super-secret-token".into()));
    let forged_path = dir.path.join("profile.json");
    fs::write(&forged_path, serde_json::to_string(&forged).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&forged_path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    let other_ports = Ports::new();
    let (status, _stdout, stderr) = run_to_exit(&dir.path, other_ports, Duration::from_secs(15));
    assert!(
        !status.success(),
        "busy profile must still reject second instance"
    );
    assert!(stderr.contains("already in use"), "{stderr}");
    assert!(
        !stderr.contains("9.9.9-forged")
            && !stderr.contains("super-secret-token")
            && !stderr.contains("http://127.0.0.1:1"),
        "invalid discovery content must not be trusted/displayed: {stderr}"
    );
    assert!(http_ready(ports.web), "running owner stays healthy");
    first.kill();
}

#[test]
fn incompatible_newer_schema_is_rejected_before_any_runtime_or_database_write() {
    let _serial = serial_test_guard();
    let dir = TempDir::new("schema-newer");
    let db_path = dir.path.join("history.sqlite");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE requests (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                client_ip TEXT,
                scheme TEXT NOT NULL,
                method TEXT NOT NULL,
                host TEXT NOT NULL,
                path TEXT NOT NULL,
                status INTEGER,
                duration_ms INTEGER,
                app TEXT,
                app_source TEXT,
                req_headers TEXT NOT NULL,
                req_body BLOB,
                req_truncated INTEGER NOT NULL DEFAULT 0,
                resp_headers TEXT NOT NULL,
                resp_body BLOB,
                resp_truncated INTEGER NOT NULL DEFAULT 0,
                content_type TEXT,
                error TEXT
            );
            INSERT INTO requests (ts, scheme, method, host, path, req_headers, resp_headers)
            VALUES (100, 'http', 'GET', 'future.test', '/keep', '[]', '[]');
            CREATE TABLE proxybot_schema_meta (
                id INTEGER PRIMARY KEY,
                generation INTEGER NOT NULL,
                min_reader INTEGER NOT NULL,
                max_writer INTEGER NOT NULL
            );
            INSERT INTO proxybot_schema_meta VALUES (1, 2, 2, 2);
            "#,
        )
        .unwrap();
    }
    let bytes_before = fs::read(&db_path).unwrap();
    let ports = Ports::new();
    let (status, _stdout, stderr) = run_to_exit(&dir.path, ports, Duration::from_secs(15));
    assert!(!status.success(), "newer schema must fail");
    assert!(
        stderr.contains("schema") && stderr.contains("refusing before any write"),
        "{stderr}"
    );
    assert_eq!(
        fs::read(&db_path).unwrap(),
        bytes_before,
        "DB must not be written"
    );
    assert!(!dir.path.join("ca.pem").exists());
    assert!(!dir.path.join("ca.key").exists());
    assert!(!dir.path.join("profile.json").exists());
    assert!(!dir.path.join("rules").join("apps.yaml").exists());

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let kept: (String, String) = conn
        .query_row("SELECT host, path FROM requests WHERE id = 1", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(kept, ("future.test".into(), "/keep".into()));
    let meta: (i64, i64, i64) = conn
        .query_row(
            "SELECT generation, min_reader, max_writer FROM proxybot_schema_meta",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(meta, (2, 2, 2));
    drop(conn);
    for port in [ports.proxy, ports.transparent, ports.web, ports.ca] {
        TcpListener::bind(("127.0.0.1", port)).unwrap();
    }
}
