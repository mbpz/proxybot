//! Gateway supervisor and lifecycle.
//!
//! `gateway start` launches a detached supervisor that owns sing-box, applies
//! pf route-to rules, records exit status, and restores network state when the
//! child exits. `gateway stop` signals the supervisor; repeated stops are safe.

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ANCHOR: &str = "com.apple/proxybot-tun";
static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    instance_id: String,
    supervisor_pid: u32,
    singbox_pid: Option<u32>,
    started_at: i64,
    last_heartbeat_at: i64,
    state: String,
    exit_code: Option<i32>,
    exit_signal: Option<i32>,
    exit_reason: Option<String>,
    recovery_status: String,
    #[serde(default)]
    recovery_errors: Vec<String>,
    tun: String,
    iface: String,
    #[serde(default)]
    lan_ip: String,
    cidr: String,
    peer: String,
    local: String,
    previous_forwarding: String,
    config: String,
    log_dir: String,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn state_dir() -> PathBuf {
    PathBuf::from("/tmp/proxybot-gateway")
}
fn state_path() -> PathBuf {
    state_dir().join("state.json")
}
fn instance_dir(id: &str) -> PathBuf {
    state_dir().join("instances").join(id)
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("rename {}", path.display()))?;
    Ok(())
}

fn write_state(state: &State) -> Result<()> {
    atomic_write(&state_path(), &serde_json::to_vec_pretty(state)?)
}

fn read_state() -> Option<State> {
    serde_json::from_str(&fs::read_to_string(state_path()).ok()?).ok()
}

const LOG_LIMIT: u64 = 2 * 1024 * 1024;

fn rotate_if_needed(path: &Path) {
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if size <= LOG_LIMIT {
        return;
    }
    let _ = fs::remove_file(path.with_extension("log.2"));
    let _ = fs::rename(path.with_extension("log.1"), path.with_extension("log.2"));
    let _ = fs::rename(path, path.with_extension("log.1"));
}

fn append_log(path: &Path, bytes: &[u8]) {
    rotate_if_needed(path);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(bytes);
    }
}

fn log_line(dir: &Path, name: &str, message: &str) {
    let line = format!(
        "{} {}\n",
        chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        message
    );
    append_log(&dir.join(name), line.as_bytes());
}

fn lock_path() -> PathBuf {
    state_dir().join("lock")
}

fn acquire_lock(path: &Path, message: &str) -> Result<File> {
    fs::create_dir_all(state_dir())?;
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(path)?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        bail!("{message}");
    }
    Ok(file)
}

fn acquire_supervisor_lock() -> Result<File> {
    acquire_lock(&lock_path(), "another gateway supervisor holds the instance lock")
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim() == "0")
        .unwrap_or(false)
}

fn alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .map(|out| out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty())
        .unwrap_or(false)
}

fn process_command(pid: u32) -> String {
    output("ps", &["-p", &pid.to_string(), "-o", "command="]).unwrap_or_default()
}

fn terminate_state_child(state: &State) -> Result<()> {
    let Some(pid) = state.singbox_pid else { return Ok(()); };
    if !alive(pid) {
        return Ok(());
    }
    // Only kill a process that still carries this instance's config path; never
    // kill a recycled PID.
    if !process_command(pid).contains(&state.config) {
        log_line(
            Path::new(&state.log_dir),
            "supervisor.log",
            &format!("orphan pid {pid} does not reference this instance; not killing"),
        );
        return Ok(());
    }
    let status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .context("signal orphan sing-box")?;
    if !status.success() && alive(pid) {
        bail!("kill -TERM {pid} failed with {status}");
    }
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(5) && alive(pid) {
        thread::sleep(Duration::from_millis(100));
    }
    if alive(pid) {
        let status = Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status()
            .context("force kill orphan sing-box")?;
        if !status.success() && alive(pid) {
            bail!("kill -KILL {pid} failed with {status}");
        }
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(2) && alive(pid) {
            thread::sleep(Duration::from_millis(100));
        }
        if alive(pid) {
            bail!("sing-box pid {pid} is still alive after SIGKILL");
        }
    }
    Ok(())
}

fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(cmd)
        .args(args)
        .status()
        .with_context(|| format!("run {cmd}"))?;
    if !status.success() {
        bail!("{cmd} {} failed with {status}", args.join(" "));
    }
    Ok(())
}

fn output(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd).args(args).output().with_context(|| format!("run {cmd}"))?;
    if !out.status.success() {
        bail!("{cmd} {} failed", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn proxyport_open() -> bool {
    TcpStream::connect_timeout(&"127.0.0.1:8088".parse().expect("addr"), Duration::from_millis(500)).is_ok()
}

fn find_singbox(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        bail!("sing-box binary not found: {}", path.display());
    }
    if let Ok(path) = std::env::var("PROXYBOT_SINGBOX_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
    }
    for candidate in ["/tmp/singbox-src/sing-box", "/opt/homebrew/bin/sing-box", "/usr/local/bin/sing-box"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Ok(path);
        }
    }
    if let Ok(path) = output("sh", &["-c", "command -v sing-box"]) {
        if !path.is_empty() {
            return Ok(PathBuf::from(path));
        }
    }
    bail!("sing-box not found. Pass --singbox <path> or set PROXYBOT_SINGBOX_BIN")
}

fn wait_tun(tun: &str) -> Result<()> {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if Command::new("ifconfig").arg(tun).output().map(|o| o.status.success()).unwrap_or(false) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!("{tun} did not appear")
}

fn install_pf(state: &State, dir: &Path) -> Result<()> {
    let pf_conf = dir.join("pf.conf");
    let rules = format!(
        "pass in quick on {iface} inet from {cidr} to 224.0.0.0/4 keep state\n\
         pass in quick on {iface} inet from {cidr} to 255.255.255.255/32 keep state\n\
         pass in quick on {iface} route-to ({tun} {peer}) inet from {cidr} to ! {cidr} keep state\n",
        iface = state.iface,
        cidr = state.cidr,
        tun = state.tun,
        peer = state.peer
    );
    fs::write(&pf_conf, rules)?;
    run("pfctl", &["-n", "-f", pf_conf.to_str().unwrap_or_default()])?;
    for anchor in ["com.apple/proxybot", "com.apple/proxybot-nat", "com.apple/proxybot-rdr", ANCHOR] {
        let _ = Command::new("pfctl").args(["-a", anchor, "-F", "all"]).status();
    }
    run("pfctl", &["-a", ANCHOR, "-f", pf_conf.to_str().unwrap_or_default()])?;
    run("sysctl", &["-w", "net.inet.ip.forwarding=1"])?;
    Ok(())
}

/// Operations used by network recovery. The trait keeps fault-injection tests
/// away from the host's real pf/sysctl state.
trait RecoveryOps {
    fn flush_anchor(&mut self, anchor: &str) -> Result<()>;
    fn read_forwarding(&mut self) -> Result<String>;
    fn write_forwarding(&mut self, value: &str) -> Result<()>;
}

struct RealRecoveryOps;

impl RecoveryOps for RealRecoveryOps {
    fn flush_anchor(&mut self, anchor: &str) -> Result<()> {
        run("pfctl", &["-a", anchor, "-F", "all"]).with_context(|| format!("flush anchor {anchor}"))
    }

    fn read_forwarding(&mut self) -> Result<String> {
        output("sysctl", &["-n", "net.inet.ip.forwarding"])
            .context("read net.inet.ip.forwarding")
    }

    fn write_forwarding(&mut self, value: &str) -> Result<()> {
        run("sysctl", &["-w", &format!("net.inet.ip.forwarding={value}")])
            .with_context(|| format!("restore forwarding to {value}"))
    }
}

fn restore_network_using(
    state: &State,
    dir: &Path,
    ops: &mut dyn RecoveryOps,
    injected_failure: Option<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for anchor in ["com.apple/proxybot", "com.apple/proxybot-nat", "com.apple/proxybot-rdr", ANCHOR] {
        if let Err(error) = ops.flush_anchor(anchor) {
            failures.push(format!("flush anchor {anchor}: {error:#}"));
        }
    }
    // Only restore forwarding if it is still the value we enabled; do not
    // overwrite a later user/network change.
    match ops.read_forwarding() {
        Ok(current) if current.trim() == "1" => {
            if let Err(error) = ops.write_forwarding(&state.previous_forwarding) {
                failures.push(format!("restore forwarding: {error:#}"));
            }
        }
        Ok(_) => {}
        Err(error) => failures.push(format!("read forwarding: {error:#}")),
    }
    if let Some(error) = injected_failure {
        failures.push(error);
    }
    log_line(dir, "recovery.log", &format!("restore instance={} failures={:?}", state.instance_id, failures));
    failures
}

/// Restore only what this instance changed. Idempotent; returns all failures so
/// callers can continue independent cleanup and report every error.
fn restore_network(state: &State, dir: &Path) -> Vec<String> {
    let injected = if std::env::var("PROXYBOT_RECOVERY_FAIL").ok().as_deref() == Some("1") {
        Some("injected recovery failure (PROXYBOT_RECOVERY_FAIL=1)".to_string())
    } else {
        None
    };
    let mut ops = RealRecoveryOps;
    restore_network_using(state, dir, &mut ops, injected)
}

fn terminate_child(child: &mut Child, dir: &Path) -> Result<()> {
    let pid = child.id().to_string();
    let _ = Command::new("kill").args(["-TERM", &pid]).status();
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if child.try_wait().context("wait for sing-box")?.is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    if let Err(error) = child.kill() {
        if child.try_wait().ok().flatten().is_none() {
            return Err(error).context("kill sing-box after graceful-stop timeout");
        }
    }
    child.wait().context("wait for sing-box after SIGKILL")?;
    log_line(dir, "supervisor.log", "child exceeded graceful-stop timeout; killed");
    Ok(())
}

fn exit_status_fields(status: &std::process::ExitStatus) -> (Option<i32>, Option<i32>, &'static str) {
    if let Some(code) = status.code() {
        // sing-box handles SIGTERM and can exit 0; from the supervisor's point
        // of view any child exit while running is still unexpected.
        (Some(code), None, "unexpected_child_exit")
    } else if let Some(signal) = status.signal() {
        (None, Some(signal), "signal_terminated")
    } else {
        (None, None, "unexpected_child_exit")
    }
}

fn signal_handler(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGTERM, signal_handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, signal_handler as *const () as libc::sighandler_t);
    }
}

pub fn start(
    block_quic: bool,
    singbox: Option<PathBuf>,
    tun: String,
    client_ip: Option<String>,
    devices: Option<PathBuf>,
) -> Result<()> {
    if !is_root() {
        bail!("gateway start requires root: sudo proxybot gateway start");
    }
    let _start_lock = acquire_lock(
        &state_dir().join("start.lock"),
        "another gateway start is already in progress",
    )?;
    if crate::launchd::service_installed() {
        eprintln!("launchd service is installed; delegating to its configured arguments");
        return crate::launchd::start_service();
    }
    if let Some(old) = read_state() {
        if alive(old.supervisor_pid) {
            bail!("gateway already running (instance {}, supervisor pid {})", old.instance_id, old.supervisor_pid);
        }
        let instance_id = old.instance_id.clone();
        let mut errors = Vec::new();
        if let Err(error) = terminate_state_child(&old) {
            errors.push(format!("terminate sing-box: {error:#}"));
        }
        errors.extend(restore_network(&old, Path::new(&old.log_dir)));
        if !errors.is_empty() {
            let mut failed = old;
            failed.state = "recovery_failed".into();
            failed.recovery_status = "failed".into();
            failed.recovery_errors = errors.clone();
            let write_error = write_state(&failed)
                .err()
                .map(|error| format!("; failed to persist recovery_failed state: {error:#}"))
                .unwrap_or_default();
            bail!(
                "previous gateway instance {instance_id} recovery failed: {}{write_error}; retry `sudo proxybot gateway stop`",
                errors.join("; ")
            );
        }
        let _ = fs::remove_file(state_path());
    }
    if !proxyport_open() {
        bail!("ProxyBot is not listening on 127.0.0.1:8088; start `proxybot start` first");
    }
    let bin = find_singbox(singbox.as_deref())?;
    write_policy(block_quic);
    let instance = format!("{}-{}", now_ms(), std::process::id());
    let dir = instance_dir(&instance);
    fs::create_dir_all(&dir)?;
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("proxybot"));
    let supervisor_log = File::create(dir.join("supervisor.log"))?;
    let mut cmd = Command::new("/usr/bin/nohup");
    cmd.arg(exe)
        .args(["gateway", "supervise", "--instance", &instance, "--singbox"])
        .arg(&bin)
        .args(["--tun", &tun]);
    if let Some(client_ip) = client_ip.as_deref() {
        cmd.args(["--client-ip", client_ip]);
    }
    if let Some(devices) = devices.as_deref() {
        cmd.arg("--devices").arg(devices);
    }
    if block_quic {
        cmd.arg("--block-quic");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(supervisor_log.try_clone()?))
        .stderr(Stdio::from(supervisor_log));
    cmd.spawn().context("start gateway supervisor")?;

    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut last_state = String::from("starting");
    while std::time::Instant::now() < deadline {
        if let Some(state) = read_state() {
            last_state = state.state.clone();
            match state.state.as_str() {
                "running" => {
                    println!("gateway started");
                    println!("  instance {}  supervisor {}  sing-box {}", state.instance_id, state.supervisor_pid, state.singbox_pid.unwrap_or(0));
                    println!("  interface {}  LAN {}  TUN {}", state.iface, state.cidr, state.tun);
                    println!("  QUIC/UDP 443: {}", if block_quic { "blocked" } else { "direct" });
                    println!("  logs {}", dir.display());
                    return Ok(());
                }
                "exited" | "recovery_failed" => break,
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    // Do not leave a half-started supervisor behind when start times out or
    // observes a terminal state.
    if let Some(current) = read_state() {
        if alive(current.supervisor_pid) {
            let _ = Command::new("kill")
                .args(["-TERM", &current.supervisor_pid.to_string()])
                .status();
            let wait = std::time::Instant::now();
            while wait.elapsed() < Duration::from_secs(5) && alive(current.supervisor_pid) {
                thread::sleep(Duration::from_millis(100));
            }
            let _ = Command::new("kill")
                .args(["-KILL", &current.supervisor_pid.to_string()])
                .status();
        }
    }
    let tail = fs::read_to_string(dir.join("supervisor.log")).unwrap_or_default();
    let child_tail = fs::read_to_string(dir.join("sing-box.log")).unwrap_or_default();
    bail!(
        "gateway failed to become healthy (last state: {last_state})\n--- supervisor ---\n{tail}\n--- sing-box ---\n{child_tail}"
    );
}

fn write_policy(block_quic: bool) {
    let Some(user) = std::env::var("SUDO_USER").ok() else { return; };
    let path = PathBuf::from(format!("/Users/{user}/Library/Application Support/ProxyBot/quic-policy"));
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, if block_quic { "block" } else { "direct" });
}

#[derive(clap::Args)]
pub struct SuperviseArgs {
    #[arg(long)]
    pub instance: String,
    #[arg(long)]
    pub block_quic: bool,
    #[arg(long)]
    pub singbox: PathBuf,
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    #[arg(long)]
    pub client_ip: Option<String>,
    #[arg(long)]
    pub devices: Option<PathBuf>,
}

pub fn supervise(args: SuperviseArgs) -> Result<()> {
    if !is_root() {
        bail!("gateway supervise requires root");
    }
    let dir = instance_dir(&args.instance);
    fs::create_dir_all(&dir)?;
    let _instance_lock = acquire_supervisor_lock()?;
    install_signal_handlers();
    let detected = crate::gateway::detect(8089)?;
    let config_path = dir.join("singbox.json");
    let config = if let Some(path) = args.devices.as_deref() {
        let devices = crate::singbox_config::load_devices(path)?;
        crate::singbox_config::build_config_devices(
            "127.0.0.1:8088",
            &args.tun,
            "127.0.0.1:8089",
            args.block_quic,
            &devices,
        )?
    } else {
        crate::singbox_config::build_config(
            "127.0.0.1:8088",
            &args.tun,
            "127.0.0.1:8089",
            args.block_quic,
            args.client_ip.as_deref(),
        )
    };
    fs::write(&config_path, serde_json::to_vec_pretty(&config)?)?;
    let previous_forwarding = output("sysctl", &["-n", "net.inet.ip.forwarding"]).unwrap_or_else(|_| "0".into());
    let mut state = State {
        instance_id: args.instance.clone(),
        supervisor_pid: std::process::id(),
        singbox_pid: None,
        started_at: now_ms(),
        last_heartbeat_at: now_ms(),
        state: "starting".into(),
        exit_code: None,
        exit_signal: None,
        exit_reason: None,
        recovery_status: "not_needed".into(),
        recovery_errors: Vec::new(),
        tun: args.tun.clone(),
        iface: detected.interface,
        lan_ip: detected.lan_ip,
        cidr: detected.lan_cidr,
        peer: "10.255.0.2".into(),
        local: "10.255.0.1".into(),
        previous_forwarding,
        config: config_path.display().to_string(),
        log_dir: dir.display().to_string(),
    };
    write_state(&state)?;
    log_line(&dir, "supervisor.log", &format!("supervisor start instance={}", args.instance));

    let check = Command::new(&args.singbox)
        .args(["check", "-c", config_path.to_str().unwrap_or_default()])
        .status();
    if !check.map(|status| status.success()).unwrap_or(false) {
        state.state = "exited".into();
        state.exit_reason = Some("startup_failed".into());
        state.recovery_status = "success".into();
        write_state(&state)?;
        log_line(&dir, "supervisor.log", "sing-box config check failed");
        bail!("sing-box config check failed");
    }

    let mut child = match Command::new(&args.singbox)
        .args(["run", "-c"])
        .arg(&config_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            state.state = "exited".into();
            state.exit_reason = Some("startup_failed".into());
            state.recovery_status = "success".into();
            write_state(&state)?;
            log_line(&dir, "supervisor.log", &format!("spawn failed: {error}"));
            bail!("spawn sing-box: {error}");
        }
    };
    state.singbox_pid = Some(child.id());
    write_state(&state)?;
    let log_path = Arc::new(dir.join("sing-box.log"));
    let log_lock = Arc::new(Mutex::new(()));
    for stream in [
        child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
        child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let path = log_path.clone();
        let lock = log_lock.clone();
        std::thread::spawn(move || {
            let mut stream = stream;
            let mut buffer = [0u8; 8192];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let _guard = lock.lock().ok();
                        append_log(&path, &buffer[..n]);
                    }
                }
            }
        });
    }

    if let Err(error) = wait_tun(&args.tun) {
        let mut errors = Vec::new();
        if let Err(error) = child.kill() {
            errors.push(format!("kill sing-box: {error:#}"));
        }
        match child.wait() {
            Ok(status) => state.exit_code = status.code(),
            Err(error) => errors.push(format!("wait for sing-box: {error:#}")),
        }
        state.exit_reason = Some("healthcheck_failed".into());
        log_line(&dir, "supervisor.log", &format!("TUN health check failed: {error}"));
        return finish_supervisor_recovery(&mut state, &dir, errors);
    }
    if let Err(error) = run("ifconfig", &[&state.tun, "inet", &state.local, &state.peer, "up"]) {
        let mut errors = Vec::new();
        if let Err(error) = child.kill() {
            errors.push(format!("kill sing-box: {error:#}"));
        }
        if let Err(error) = child.wait() {
            errors.push(format!("wait for sing-box: {error:#}"));
        }
        state.exit_reason = Some("startup_failed".into());
        log_line(&dir, "supervisor.log", &format!("ifconfig failed: {error}"));
        return finish_supervisor_recovery(&mut state, &dir, errors);
    }
    if let Err(error) = install_pf(&state, &dir) {
        let mut errors = Vec::new();
        if let Err(error) = child.kill() {
            errors.push(format!("kill sing-box: {error:#}"));
        }
        if let Err(error) = child.wait() {
            errors.push(format!("wait for sing-box: {error:#}"));
        }
        errors.extend(restore_network(&state, &dir));
        state.exit_reason = Some("startup_failed".into());
        log_line(&dir, "supervisor.log", &format!("pf install failed: {error}"));
        return finish_supervisor_recovery(&mut state, &dir, errors);
    }

    state.state = "running".into();
    state.last_heartbeat_at = now_ms();
    write_state(&state)?;
    log_line(&dir, "supervisor.log", "gateway running");

    let mut last_heartbeat = std::time::Instant::now();
    let mut recovery_errors = Vec::new();
    loop {
        if STOP.load(Ordering::SeqCst) {
            state.state = "stopping".into();
            if let Err(error) = write_state(&state) {
                recovery_errors.push(format!("persist stopping state: {error:#}"));
            }
            log_line(&dir, "supervisor.log", "stop requested");
            if let Err(error) = terminate_child(&mut child, &dir) {
                recovery_errors.push(format!("terminate sing-box: {error:#}"));
            }
            state.exit_reason = Some("supervisor_stop_requested".into());
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let (code, signal, reason) = exit_status_fields(&status);
            state.exit_code = code;
            state.exit_signal = signal;
            state.exit_reason = Some(reason.into());
            state.state = "recovering".into();
            write_state(&state)?;
            log_line(&dir, "supervisor.log", &format!("child exited code={code:?} signal={signal:?} reason={reason}"));
            break;
        }
        if last_heartbeat.elapsed() >= Duration::from_secs(2) {
            state.last_heartbeat_at = now_ms();
            if let Err(error) = write_state(&state) {
                log_line(&dir, "supervisor.log", &format!("heartbeat write failed: {error}"));
            }
            last_heartbeat = std::time::Instant::now();
        }
        thread::sleep(Duration::from_millis(200));
    }

    log_line(&dir, "recovery.log", "network recovery start");
    recovery_errors.extend(restore_network(&state, &dir));
    finish_supervisor_recovery(&mut state, &dir, recovery_errors)
}

fn finish_supervisor_recovery(state: &mut State, dir: &Path, errors: Vec<String>) -> Result<()> {
    if errors.is_empty() {
        state.recovery_status = "success".into();
        state.recovery_errors.clear();
        state.state = if state.exit_reason.as_deref() == Some("supervisor_stop_requested") {
            "stopped"
        } else {
            "exited"
        }
        .into();
        write_state(state).context("persist recovered gateway state")?;
        log_line(dir, "supervisor.log", &format!("supervisor exit state={} recovery={}", state.state, state.recovery_status));
        return Ok(());
    }
    state.recovery_status = "failed".into();
    state.recovery_errors = errors.clone();
    state.state = "recovery_failed".into();
    let write_result = write_state(state);
    for error in &errors {
        log_line(dir, "supervisor.log", &format!("recovery error: {error}"));
    }
    log_line(dir, "supervisor.log", &format!("supervisor exit state={} recovery={}", state.state, state.recovery_status));
    if let Err(error) = write_result {
        bail!(
            "gateway recovery failed: {}; also failed to persist state: {error:#}",
            errors.join("; ")
        );
    }
    Err(anyhow!(
        "gateway recovery failed: {}; state=recovery_failed; retry: sudo proxybot gateway stop",
        errors.join("; ")
    ))
}

trait StopSystem {
    fn read_state(&mut self) -> Option<State>;
    fn write_state(&mut self, state: &State) -> Result<()>;
    fn alive(&mut self, pid: u32) -> bool;
    fn terminate_child(&mut self, state: &State) -> Result<()>;
    fn signal_supervisor(&mut self, pid: u32, force: bool) -> Result<()>;
    fn restore_network(&mut self, state: &State) -> Vec<String>;
    fn sleep(&mut self, duration: Duration);
}

struct RealStopSystem;

fn signal_pid(pid: u32, signal: &str) -> Result<()> {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .status()
        .context("run kill")?;
    if !status.success() {
        bail!("kill {signal} {pid} failed with {status}");
    }
    Ok(())
}

impl StopSystem for RealStopSystem {
    fn read_state(&mut self) -> Option<State> {
        read_state()
    }

    fn write_state(&mut self, state: &State) -> Result<()> {
        write_state(state)
    }

    fn alive(&mut self, pid: u32) -> bool {
        alive(pid)
    }

    fn terminate_child(&mut self, state: &State) -> Result<()> {
        terminate_state_child(state)
    }

    fn signal_supervisor(&mut self, pid: u32, force: bool) -> Result<()> {
        let signal = if force { "-KILL" } else { "-TERM" };
        match signal_pid(pid, signal) {
            Ok(()) => Ok(()),
            Err(_) if !alive(pid) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn restore_network(&mut self, state: &State) -> Vec<String> {
        restore_network(state, Path::new(&state.log_dir))
    }

    fn sleep(&mut self, duration: Duration) {
        thread::sleep(duration);
    }
}

#[derive(Clone, Copy)]
struct StopTimings {
    grace: Duration,
    poll: Duration,
    kill_grace: Duration,
}

impl Default for StopTimings {
    fn default() -> Self {
        Self {
            grace: Duration::from_secs(15),
            poll: Duration::from_millis(200),
            kill_grace: Duration::from_secs(2),
        }
    }
}

pub fn stop() -> Result<()> {
    if !is_root() {
        bail!("gateway stop requires root: sudo proxybot gateway stop");
    }
    let mut system = RealStopSystem;
    stop_with_system(&mut system, StopTimings::default())
}

fn stop_with_system(system: &mut dyn StopSystem, timings: StopTimings) -> Result<()> {
    let Some(mut state) = system.read_state() else {
        println!("gateway is not running");
        return Ok(());
    };
    if state.state == "stopped"
        && state.recovery_status == "success"
        && !system.alive(state.supervisor_pid)
    {
        println!("gateway is already stopped");
        return Ok(());
    }
    if !system.alive(state.supervisor_pid) {
        println!("gateway supervisor is not running; recovering stale state");
        return stop_stale(system, state);
    }

    let supervisor_pid = state.supervisor_pid;
    state.state = "stopping".into();
    let mut errors = Vec::new();
    if let Err(error) = system.write_state(&state) {
        errors.push(format!("persist stopping state: {error:#}"));
    }
    if let Err(error) = system.signal_supervisor(supervisor_pid, false) {
        errors.push(format!("signal supervisor {supervisor_pid}: {error:#}"));
    }

    let deadline = std::time::Instant::now() + timings.grace;
    let mut terminal: Option<State> = None;
    loop {
        if let Some(current) = system.read_state() {
            if matches!(current.state.as_str(), "exited" | "stopped" | "recovery_failed") {
                terminal = Some(current);
                break;
            }
        }
        if !system.alive(supervisor_pid) || std::time::Instant::now() >= deadline {
            break;
        }
        system.sleep(timings.poll);
    }

    if let Some(mut current) = terminal {
        if current.recovery_status == "success" && current.state != "recovery_failed" {
            let exit_deadline = std::time::Instant::now() + timings.kill_grace;
            while system.alive(supervisor_pid) && std::time::Instant::now() < exit_deadline {
                system.sleep(timings.poll);
            }
            if !system.alive(supervisor_pid) {
                if current.state != "stopped" {
                    current.state = "stopped".into();
                    current.recovery_errors.clear();
                    if let Err(error) = system.write_state(&current) {
                        bail!("gateway stopped, but failed to persist stopped state: {error:#}");
                    }
                }
                println!("gateway stopped (recovery: success)");
                return Ok(());
            }
        } else {
            // The supervisor reported recovery_failed. Preserve its persisted
            // retry diagnostics and return them instead of claiming success.
            let mut wait = std::time::Instant::now() + timings.kill_grace;
            while system.alive(supervisor_pid) && std::time::Instant::now() < wait {
                system.sleep(timings.poll);
            }
            if system.alive(supervisor_pid) {
                if let Err(error) = system.signal_supervisor(supervisor_pid, true) {
                    current.recovery_errors.push(format!("force kill supervisor {supervisor_pid}: {error:#}"));
                }
                wait = std::time::Instant::now() + timings.kill_grace;
                while system.alive(supervisor_pid) && std::time::Instant::now() < wait {
                    system.sleep(timings.poll);
                }
                if system.alive(supervisor_pid) {
                    current
                        .recovery_errors
                        .push(format!("supervisor pid {supervisor_pid} is still alive after SIGKILL"));
                }
            }
            if current.recovery_errors.is_empty() {
                current.recovery_errors.push("supervisor reported recovery_failed".into());
            }
            if let Err(error) = system.write_state(&current) {
                current
                    .recovery_errors
                    .push(format!("persist recovery_failed state: {error:#}"));
            }
            return Err(stop_failure(&current));
        }
        state = current;
    }

    // Supervisor ignored TERM or died without writing a terminal state. Force
    // it down, then keep trying every independent cleanup step.
    // The supervisor may have written a newer state (for example its
    // sing-box_pid) after our last poll; use the freshest record before
    // terminating orphan processes.
    if let Some(latest) = system.read_state() {
        if latest.state == "recovery_failed" {
            return Err(stop_failure(&latest));
        }
        state = latest;
    }
    if state.state != "stopping" {
        state.state = "stopping".into();
        if let Err(error) = system.write_state(&state) {
            errors.push(format!("persist stopping state: {error:#}"));
        }
    }
    if system.alive(supervisor_pid) {
        if let Err(error) = system.signal_supervisor(supervisor_pid, true) {
            errors.push(format!("force kill supervisor {supervisor_pid}: {error:#}"));
        }
        let kill_deadline = std::time::Instant::now() + timings.kill_grace;
        while system.alive(supervisor_pid) && std::time::Instant::now() < kill_deadline {
            system.sleep(timings.poll);
        }
        if system.alive(supervisor_pid) {
            errors.push(format!("supervisor pid {supervisor_pid} is still alive after SIGKILL"));
        }
    }
    if let Err(error) = system.terminate_child(&state) {
        errors.push(format!("terminate sing-box: {error:#}"));
    }
    errors.extend(system.restore_network(&state));
    apply_stop_outcome(system, &mut state, errors)
}

fn stop_stale(system: &mut dyn StopSystem, mut state: State) -> Result<()> {
    let mut errors = Vec::new();
    // Re-read so a supervisor that wrote a newer state (for example its
    // sing-box_pid) just before dying is cleaned up with the latest identity.
    if let Some(latest) = system.read_state() {
        if latest.state == "stopped"
            && latest.recovery_status == "success"
            && !system.alive(latest.supervisor_pid)
        {
            println!("gateway is already stopped");
            return Ok(());
        }
        state = latest;
    }
    state.state = "recovering".into();
    if let Err(error) = system.write_state(&state) {
        errors.push(format!("persist recovering state: {error:#}"));
    }
    if let Err(error) = system.terminate_child(&state) {
        errors.push(format!("terminate sing-box: {error:#}"));
    }
    errors.extend(system.restore_network(&state));
    apply_stop_outcome(system, &mut state, errors)
}

fn apply_stop_outcome(
    system: &mut dyn StopSystem,
    state: &mut State,
    mut errors: Vec<String>,
) -> Result<()> {
    state.recovery_errors = errors.clone();
    if errors.is_empty() {
        state.recovery_status = "success".into();
        state.state = "stopped".into();
        system
            .write_state(state)
            .context("persist stopped gateway state")?;
        println!("gateway stopped (recovery: success)");
        return Ok(());
    }
    state.recovery_status = "failed".into();
    state.state = "recovery_failed".into();
    let write_result = system.write_state(state);
    for error in &errors {
        eprintln!("gateway stop: {error}");
    }
    if let Err(error) = write_result {
        errors.push(format!("persist recovery_failed state: {error:#}"));
    }
    eprintln!("gateway stop: recovery incomplete; state=recovery_failed. Fix the cause, then retry: sudo proxybot gateway stop");
    Err(anyhow!("gateway stop failed: {}", errors.join("; ")))
}

fn stop_failure(state: &State) -> anyhow::Error {
    let details = if state.recovery_errors.is_empty() {
        format!("state={} recovery={}", state.state, state.recovery_status)
    } else {
        state.recovery_errors.join("; ")
    };
    anyhow!(
        "gateway stop failed: {details}; state={}; retry after fixing the cause: sudo proxybot gateway stop",
        state.state
    )
}

fn tun_inet(tun: &str) -> Option<String> {
    let text = output("ifconfig", &[tun]).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix("inet ").map(str::to_string))
        .map(|line| line.split_whitespace().next().unwrap_or_default().to_string())
}

pub fn status() -> Result<()> {
    // CLI output may be piped to `head`/`grep -q`; use normal SIGPIPE behavior
    // instead of Rust's panic-on-EPIPE (release builds abort on panic).
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let Some(state) = read_state() else {
        println!("gateway: stopped");
        return Ok(());
    };
    let supervisor_alive = alive(state.supervisor_pid);
    let heartbeat_age = now_ms().saturating_sub(state.last_heartbeat_at) / 1000;
    let child_alive = state.singbox_pid.map(alive).unwrap_or(false);
    let tun_present = Command::new("ifconfig")
        .arg(&state.tun)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let tun_addr = tun_inet(&state.tun);
    let proxy_open = proxyport_open();
    let current_network = crate::gateway::detect(8089).ok();
    let network_changed = match current_network.as_ref() {
        Some(net) => {
            net.interface != state.iface
                || net.lan_cidr != state.cidr
                || (!state.lan_ip.is_empty() && net.lan_ip != state.lan_ip)
        }
        None => true,
    };
    let unhealthy =
        !supervisor_alive || !child_alive || !tun_present || heartbeat_age > 10 || network_changed;
    let display = if state.state == "running" && unhealthy {
        "stale"
    } else if state.state == "running" {
        "running"
    } else {
        state.state.as_str()
    };
    println!("gateway: {display}");
    println!("  instance {}  supervisor {}  sing-box {:?}", state.instance_id, state.supervisor_pid, state.singbox_pid);
    println!("  heartbeat {}s ago  recovery {}", heartbeat_age, state.recovery_status);
    for error in &state.recovery_errors {
        println!("  recovery error: {error}");
    }
    if state.state == "recovery_failed" {
        println!("  retry: sudo proxybot gateway stop");
    }
    println!(
        "  health tun={} ({}) child={} proxy={}",
        if tun_present { "up" } else { "absent" },
        tun_addr.as_deref().unwrap_or("no-ipv4"),
        if child_alive { "alive" } else { "missing" },
        if proxy_open { "ok" } else { "down" }
    );
    match current_network {
        Some(net) => {
            println!(
                "  network {} {} {} (state expected {} {} {})",
                net.interface, net.lan_ip, net.lan_cidr, state.iface, state.lan_ip, state.cidr
            );
            if net.interface != state.iface {
                println!("  stale state: network interface changed");
            } else if net.lan_cidr != state.cidr {
                println!("  stale state: LAN CIDR changed");
            } else if !state.lan_ip.is_empty() && net.lan_ip != state.lan_ip {
                println!("  stale state: LAN IP changed");
            }
        }
        None => println!("  network unknown (Wi-Fi down or default route missing)"),
    }
    if let Some(code) = state.exit_code {
        println!("  exit code {code}");
    }
    if let Some(signal) = state.exit_signal {
        println!("  exit signal {signal}");
    }
    if let Some(reason) = state.exit_reason {
        println!("  exit reason {reason}");
    }
    if !supervisor_alive && state.state == "running" {
        println!("  stale state: supervisor is not running");
    } else if supervisor_alive && !child_alive && state.state == "running" {
        println!("  stale state: sing-box is not running");
    } else if supervisor_alive && !tun_present && state.state == "running" {
        println!("  stale state: TUN interface is missing");
    } else if network_changed && state.state == "running" {
        println!("  stale state: default network/CIDR changed or unavailable");
    } else if supervisor_alive && heartbeat_age > 10 {
        println!("  stale state: heartbeat is old");
    }
    if crate::launchd::service_installed() {
        println!("  launchd service installed ({})", crate::launchd::LABEL);
    }
    println!("  logs {}", state.log_dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn rotates_logs_at_limit() {
        let path = std::env::temp_dir().join(format!("proxybot-rotate-{}.log", std::process::id()));
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("log.1"));
        let _ = fs::remove_file(path.with_extension("log.2"));
        let data = vec![b'x'; LOG_LIMIT as usize + 1];
        fs::write(&path, data).unwrap();
        rotate_if_needed(&path);
        assert!(!path.exists());
        assert!(path.with_extension("log.1").exists());
        fs::write(&path, b"new").unwrap();
        rotate_if_needed(&path); // below limit: no second rotation
        assert!(path.exists());
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("log.1"));
        let _ = fs::remove_file(path.with_extension("log.2"));
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum OnTerm {
        StayAlive,
        GracefulStop,
        GracefulRecoveryFailed,
        ExitWithoutTerminal,
    }

    struct FakeStopSystem {
        state: Option<State>,
        supervisor_alive: bool,
        child_alive: bool,
        on_term: OnTerm,
        restore_failures: VecDeque<Vec<String>>,
        terminate_failures: VecDeque<Option<String>>,
        state_updates: VecDeque<State>,
        reads: usize,
        terminated_pids: Vec<Option<u32>>,
        signals: Vec<bool>,
        restore_calls: usize,
        terminate_calls: usize,
    }

    impl StopSystem for FakeStopSystem {
        fn read_state(&mut self) -> Option<State> {
            self.reads += 1;
            if self.reads >= 2 {
                if let Some(updated) = self.state_updates.pop_front() {
                    self.state = Some(updated);
                }
            }
            self.state.clone()
        }

        fn write_state(&mut self, state: &State) -> Result<()> {
            self.state = Some(state.clone());
            Ok(())
        }

        fn alive(&mut self, pid: u32) -> bool {
            let state = self.state.as_ref();
            if state.map(|state| state.supervisor_pid) == Some(pid) {
                self.supervisor_alive
            } else if state.and_then(|state| state.singbox_pid) == Some(pid) {
                self.child_alive
            } else {
                false
            }
        }

        fn terminate_child(&mut self, state: &State) -> Result<()> {
            self.terminate_calls += 1;
            self.terminated_pids.push(state.singbox_pid);
            match self.terminate_failures.pop_front().flatten() {
                Some(message) => Err(anyhow!(message)),
                None => {
                    self.child_alive = false;
                    Ok(())
                }
            }
        }

        fn signal_supervisor(&mut self, _pid: u32, force: bool) -> Result<()> {
            self.signals.push(force);
            if force {
                self.supervisor_alive = false;
                return Ok(());
            }
            match self.on_term {
                OnTerm::StayAlive => {}
                OnTerm::GracefulStop => {
                    if let Some(state) = self.state.as_mut() {
                        state.state = "stopped".into();
                        state.recovery_status = "success".into();
                        state.recovery_errors.clear();
                    }
                    self.supervisor_alive = false;
                    self.child_alive = false;
                }
                OnTerm::GracefulRecoveryFailed => {
                    if let Some(state) = self.state.as_mut() {
                        state.state = "recovery_failed".into();
                        state.recovery_status = "failed".into();
                        state.recovery_errors =
                            vec!["supervisor: restore forwarding failed".into()];
                    }
                    self.supervisor_alive = false;
                    self.child_alive = false;
                }
                OnTerm::ExitWithoutTerminal => {
                    self.supervisor_alive = false;
                }
            }
            Ok(())
        }

        fn restore_network(&mut self, _state: &State) -> Vec<String> {
            self.restore_calls += 1;
            self.restore_failures.pop_front().unwrap_or_default()
        }

        fn sleep(&mut self, _duration: Duration) {
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn test_state(state: &str) -> State {
        State {
            instance_id: "test-instance".into(),
            supervisor_pid: 41001,
            singbox_pid: Some(41002),
            started_at: 0,
            last_heartbeat_at: now_ms(),
            state: state.into(),
            exit_code: None,
            exit_signal: None,
            exit_reason: None,
            recovery_status: "success".into(),
            recovery_errors: Vec::new(),
            tun: "utun6".into(),
            iface: "en0".into(),
            lan_ip: "192.0.2.2".into(),
            cidr: "192.0.2.0/24".into(),
            peer: "10.255.0.2".into(),
            local: "10.255.0.1".into(),
            previous_forwarding: "0".into(),
            config: "/tmp/proxybot-test/singbox.json".into(),
            log_dir: "/tmp/proxybot-test".into(),
        }
    }

    fn fake_stop(
        state: State,
        supervisor_alive: bool,
        child_alive: bool,
        on_term: OnTerm,
    ) -> FakeStopSystem {
        FakeStopSystem {
            state: Some(state),
            supervisor_alive,
            child_alive,
            on_term,
            restore_failures: VecDeque::new(),
            terminate_failures: VecDeque::new(),
            state_updates: VecDeque::new(),
            reads: 0,
            terminated_pids: Vec::new(),
            signals: Vec::new(),
            restore_calls: 0,
            terminate_calls: 0,
        }
    }

    fn test_timings() -> StopTimings {
        StopTimings {
            grace: Duration::from_millis(10),
            poll: Duration::from_millis(1),
            kill_grace: Duration::from_millis(5),
        }
    }

    #[test]
    fn stale_stop_failure_is_retryable_and_then_idempotent() {
        let mut fake = fake_stop(test_state("running"), false, true, OnTerm::StayAlive);
        fake.restore_failures
            .push_back(vec!["injected network failure".into()]);

        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        assert!(format!("{error:#}").contains("injected network failure"));
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert_eq!(state.recovery_status, "failed");
        assert_eq!(state.recovery_errors, vec!["injected network failure"]);
        assert!(!fake.child_alive, "child cleanup was still attempted");
        assert_eq!(fake.restore_calls, 1);
        assert_eq!(fake.terminate_calls, 1);

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
        assert!(state.recovery_errors.is_empty());
        assert_eq!(fake.restore_calls, 2);

        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.restore_calls, 2, "stopped state is idempotent");
        assert_eq!(fake.terminate_calls, 2);
    }

    #[test]
    fn stale_stop_refreshes_state_before_terminating_orphan() {
        let mut initial = test_state("starting");
        initial.singbox_pid = None;
        let mut updated = test_state("running");
        updated.singbox_pid = Some(42002);
        let mut fake = fake_stop(initial, false, true, OnTerm::StayAlive);
        fake.state_updates.push_back(updated);

        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.terminated_pids, vec![Some(42002)]);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
    }

    #[test]
    fn stop_continues_cleanup_and_aggregates_process_and_recovery_errors() {
        let mut fake = fake_stop(test_state("running"), false, true, OnTerm::StayAlive);
        fake.terminate_failures
            .push_back(Some("kill denied".into()));
        fake.restore_failures
            .push_back(vec!["flush anchor failed".into()]);

        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("kill denied"));
        assert!(message.contains("flush anchor failed"));
        assert_eq!(fake.restore_calls, 1, "network restore still ran");
        assert_eq!(fake.terminate_calls, 1);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert_eq!(state.recovery_errors.len(), 2);
        assert!(fake.child_alive);

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert!(!fake.child_alive);
        assert_eq!(fake.restore_calls, 2);
    }

    #[test]
    fn live_supervisor_graceful_stop_requires_recovery_success() {
        let mut fake = fake_stop(test_state("running"), true, true, OnTerm::GracefulStop);
        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.signals, vec![false]);
        assert_eq!(fake.restore_calls, 0);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
    }

    #[test]
    fn live_supervisor_failed_recovery_returns_error_and_retries() {
        let mut fake = fake_stop(
            test_state("running"),
            true,
            true,
            OnTerm::GracefulRecoveryFailed,
        );
        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        assert!(format!("{error:#}").contains("supervisor: restore forwarding failed"));
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert_eq!(fake.signals, vec![false]);
        assert_eq!(fake.restore_calls, 0);

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
        assert_eq!(fake.restore_calls, 1);
    }

    #[test]
    fn forced_stop_recovery_failure_stays_recoverable() {
        let mut fake = fake_stop(test_state("running"), true, true, OnTerm::StayAlive);
        fake.restore_failures
            .push_back(vec!["network restore injected".into()]);

        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        assert!(format!("{error:#}").contains("network restore injected"));
        assert_eq!(fake.signals, vec![false, true]);
        assert!(!fake.supervisor_alive);
        assert!(!fake.child_alive);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert_eq!(fake.restore_calls, 1);

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(fake.restore_calls, 2);
        assert_eq!(fake.signals, vec![false, true]);
    }

    #[test]
    fn crashed_supervisor_without_terminal_state_is_forced_and_recoverable() {
        let mut fake = fake_stop(
            test_state("running"),
            true,
            true,
            OnTerm::ExitWithoutTerminal,
        );
        fake.restore_failures
            .push_back(vec!["first recovery failed".into()]);
        assert!(stop_with_system(&mut fake, test_timings()).is_err());
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert_eq!(state.recovery_errors, vec!["first recovery failed"]);
        assert!(!fake.supervisor_alive);
        assert!(!fake.child_alive);
        assert_eq!(fake.restore_calls, 1);

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(fake.restore_calls, 2);
    }

    struct FakeRecoveryOps {
        flush_failures: Vec<&'static str>,
        forwarding: Result<String, String>,
        write_failure: bool,
        flushed: Vec<String>,
        written: Vec<String>,
    }

    impl RecoveryOps for FakeRecoveryOps {
        fn flush_anchor(&mut self, anchor: &str) -> Result<()> {
            self.flushed.push(anchor.to_string());
            if self.flush_failures.contains(&anchor) {
                bail!("{anchor} flush failed")
            } else {
                Ok(())
            }
        }

        fn read_forwarding(&mut self) -> Result<String> {
            self.forwarding.clone().map_err(|error| anyhow!(error))
        }

        fn write_forwarding(&mut self, value: &str) -> Result<()> {
            self.written.push(value.to_string());
            if self.write_failure {
                bail!("forwarding write failed")
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn recovery_ops_continue_after_individual_failures() {
        let state = test_state("running");
        let dir = std::env::temp_dir().join(format!(
            "proxybot-recovery-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();

        let mut ops = FakeRecoveryOps {
            flush_failures: vec!["com.apple/proxybot-rdr"],
            forwarding: Ok("1".into()),
            write_failure: true,
            flushed: Vec::new(),
            written: Vec::new(),
        };
        let errors = restore_network_using(
            &state,
            &dir,
            &mut ops,
            Some("injected recovery failure".into()),
        );
        assert_eq!(
            ops.flushed,
            vec![
                "com.apple/proxybot",
                "com.apple/proxybot-nat",
                "com.apple/proxybot-rdr",
                ANCHOR,
            ]
        );
        assert_eq!(ops.written, vec!["0"]);
        assert_eq!(errors.len(), 3);
        assert!(errors.iter().any(|error| error.contains("proxybot-rdr flush failed")));
        assert!(errors.iter().any(|error| error.contains("forwarding write failed")));
        assert!(errors.iter().any(|error| error.contains("injected recovery failure")));

        let mut already_restored = FakeRecoveryOps {
            flush_failures: Vec::new(),
            forwarding: Ok("0".into()),
            write_failure: false,
            flushed: Vec::new(),
            written: Vec::new(),
        };
        let errors = restore_network_using(&state, &dir, &mut already_restored, None);
        assert!(errors.is_empty());
        assert_eq!(already_restored.flushed.len(), 4);
        assert!(
            already_restored.written.is_empty(),
            "forwarding change by user is not overwritten"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
