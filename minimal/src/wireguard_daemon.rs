//! Detached process wrapper for the opt-in Rust-native WireGuard transport.
//!
//! The child owns the real `WireGuardTransport`; this module only persists
//! sanitized status (no private keys), handles SIGTERM, and offers explicit
//! start/stop/status for `gateway --transport wireguard`.

use crate::gateway_transport::{
    GatewayHealth, GatewayTransport, PeerContext, TrafficPolicy, WireGuardOptions,
    WireGuardTransport,
};
use crate::wireguard_runtime::WireGuardRuntimeStatus;
use anyhow::{bail, Context, Result};
use clap::Args;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STATE_DIR: &str = "/tmp/proxybot-gateway-wireguard";
static DAEMON_STOP: AtomicBool = AtomicBool::new(false);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn state_dir() -> PathBuf {
    PathBuf::from(STATE_DIR)
}

fn state_path() -> PathBuf {
    state_dir().join("state.json")
}

fn log_path() -> PathBuf {
    state_dir().join("daemon.log")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonState {
    pub pid: u32,
    pub instance_id: String,
    pub transport: String,
    pub listen_addr: Option<SocketAddr>,
    pub health: String,
    pub server_public_key: String,
    pub peers: Vec<PeerContext>,
    pub tcp_active: usize,
    pub tcp_accepted: u64,
    pub tcp_completed: u64,
    pub tcp_dropped: u64,
    pub dns_queries: u64,
    pub dns_failures: u64,
    pub rejected_packets: u64,
    pub ipv6_dropped: u64,
    pub unsupported_protocol_dropped: u64,
    pub last_error: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Args)]
pub struct DaemonArgs {
    #[arg(long)]
    pub state: PathBuf,
    #[arg(long, default_value = "127.0.0.1:8089")]
    pub handoff: SocketAddr,
    #[arg(long, default_value = "1.1.1.1:53")]
    pub dns_upstream: SocketAddr,
    #[arg(long, default_value = "0.0.0.0")]
    pub bind: IpAddr,
}

fn health_label(health: GatewayHealth) -> &'static str {
    match health {
        GatewayHealth::Stopped => "stopped",
        GatewayHealth::Starting => "starting",
        GatewayHealth::Running => "running",
        GatewayHealth::Stopping => "stopping",
        GatewayHealth::Exited => "exited",
        GatewayHealth::RecoveryFailed => "recovery_failed",
        GatewayHealth::Stale => "stale",
        GatewayHealth::Unsupported => "unsupported",
        GatewayHealth::Unknown => "unknown",
    }
}

fn daemon_state_from_runtime(status: &WireGuardRuntimeStatus, pid: u32) -> DaemonState {
    DaemonState {
        pid,
        instance_id: status.instance_id.clone(),
        transport: "wireguard".into(),
        listen_addr: status.listen_addr,
        health: health_label(status.health).into(),
        server_public_key: status.server_public_key.clone(),
        peers: status
            .peers
            .iter()
            .map(|peer| peer.context.clone())
            .collect(),
        tcp_active: status.tcp_active,
        tcp_accepted: status.tcp_accepted,
        tcp_completed: status.tcp_completed,
        tcp_dropped: status.tcp_dropped,
        dns_queries: status.dns_queries,
        dns_failures: status.dns_failures,
        rejected_packets: status.rejected_packets,
        ipv6_dropped: status.ipv6_dropped,
        unsupported_protocol_dropped: status.unsupported_protocol_dropped,
        last_error: status.last_error.clone(),
        updated_at_ms: now_ms(),
    }
}

fn write_daemon_state(state: &DaemonState) -> Result<()> {
    fs::create_dir_all(state_dir())?;
    let tmp = state_path().with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(state)?)?;
    fs::rename(&tmp, state_path())?;
    Ok(())
}

fn read_daemon_state() -> Option<DaemonState> {
    serde_json::from_str(&fs::read_to_string(state_path()).ok()?).ok()
}

fn pid_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

fn pid_is_wireguard_daemon(pid: u32) -> bool {
    let mut command = Command::new("ps");
    command.args(["-p", &pid.to_string(), "-o", "command="]);
    crate::platform::configure_ps_command(&mut command);
    command
        .output()
        .map(|output| {
            let text = String::from_utf8_lossy(&output.stdout);
            text.contains("gateway") && text.contains("wireguard-daemon")
        })
        .unwrap_or(false)
}

fn signal_handler(_: libc::c_int) {
    DAEMON_STOP.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGTERM,
            signal_handler as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGINT,
            signal_handler as *const () as libc::sighandler_t,
        );
    }
}

/// Child process entry point. It runs the real transport in the foreground
/// until SIGTERM, updating only sanitized state for the parent `status` view.
pub fn run_daemon(args: DaemonArgs) -> Result<()> {
    install_signal_handlers();
    let options = WireGuardOptions {
        state_path: args.state,
        bind_ip: args.bind,
        listen_port: None,
        handoff_addr: args.handoff,
        dns_upstream: Some(args.dns_upstream),
        max_peers: 128,
        max_tcp_connections: 64,
    };
    let transport = WireGuardTransport::new(options);
    transport.start(&TrafficPolicy::default())?;
    let pid = std::process::id();
    let mut last_write = Instant::now() - Duration::from_secs(1);
    while !DAEMON_STOP.load(Ordering::Relaxed) {
        if last_write.elapsed() >= Duration::from_millis(250) {
            if let Some(status) = transport.runtime_status() {
                if let Err(error) = write_daemon_state(&daemon_state_from_runtime(&status, pid)) {
                    eprintln!("gateway wireguard-daemon: write state: {error:#}");
                }
            }
            last_write = Instant::now();
        }
        thread::sleep(Duration::from_millis(50));
    }
    let result = transport
        .stop()
        .context("stop WireGuard daemon transport")
        .map(|_| ());
    let _ = fs::remove_file(state_path());
    result
}

/// Start the opt-in WireGuard backend as a detached child process.
pub fn start_detached(options: WireGuardOptions, policy: &TrafficPolicy) -> Result<()> {
    let preflight_transport = WireGuardTransport::new(options.clone());
    let report = preflight_transport.preflight(policy)?;
    if !report.ready {
        bail!("{}", report.issues.join("; "));
    }
    if let Some(existing) = read_daemon_state() {
        if pid_alive(existing.pid) && pid_is_wireguard_daemon(existing.pid) {
            bail!(
                "WireGuard gateway is already running (pid {})",
                existing.pid
            );
        }
        let _ = fs::remove_file(state_path());
    }
    fs::create_dir_all(state_dir()).context("create WireGuard daemon state directory")?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
        .context("open WireGuard daemon log")?;
    let log_err = log.try_clone().context("clone WireGuard daemon log")?;
    let exe = std::env::current_exe().context("resolve proxybot executable")?;
    let dns = options
        .dns_upstream
        .unwrap_or_else(|| SocketAddr::from(([1, 1, 1, 1], 53)));
    let mut child = Command::new(exe)
        .args(["gateway", "wireguard-daemon", "--state"])
        .arg(&options.state_path)
        .args(["--handoff", &options.handoff_addr.to_string()])
        .args(["--dns-upstream", &dns.to_string()])
        .args(["--bind", &options.bind_ip.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .process_group(0)
        .spawn()
        .context("spawn WireGuard gateway daemon")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(record) = read_daemon_state() {
            if record.pid == child.id() && record.health == "running" {
                println!("gateway started (WireGuard)");
                println!("  instance {}  pid {}", record.instance_id, record.pid);
                if let Some(addr) = record.listen_addr {
                    println!("  UDP {addr}");
                }
                println!("  peers {}", record.peers.len());
                return Ok(());
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let log = fs::read_to_string(log_path()).unwrap_or_default();
            bail!(
                "WireGuard gateway daemon exited before becoming ready ({status}); see {}:\n{}",
                log_path().display(),
                log.lines().rev().take(10).collect::<Vec<_>>().join("\n")
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_file(state_path());
    let log = fs::read_to_string(log_path()).unwrap_or_default();
    bail!(
        "WireGuard gateway did not become ready; see {}:\n{}",
        log_path().display(),
        log.lines().rev().take(10).collect::<Vec<_>>().join("\n")
    )
}

/// Stop the owned WireGuard daemon if its state file names a live owned
/// process. Returns false when no WireGuard daemon state exists so callers can
/// fall back to the legacy sing-box backend.
pub fn stop_detached() -> Result<bool> {
    let Some(record) = read_daemon_state() else {
        return Ok(false);
    };
    if !pid_alive(record.pid) || !pid_is_wireguard_daemon(record.pid) {
        let _ = fs::remove_file(state_path());
        return Ok(true);
    }
    unsafe {
        libc::kill(record.pid as libc::pid_t, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && pid_alive(record.pid) {
        thread::sleep(Duration::from_millis(100));
    }
    if pid_alive(record.pid) {
        if !pid_is_wireguard_daemon(record.pid) {
            bail!(
                "WireGuard daemon pid {} ownership changed; refusing to kill",
                record.pid
            );
        }
        unsafe {
            libc::kill(record.pid as libc::pid_t, libc::SIGKILL);
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = fs::remove_file(state_path());
    println!("gateway stopped (WireGuard)");
    Ok(true)
}

/// True when a sanitized state file names a live owned WireGuard daemon.
pub fn is_running() -> bool {
    read_daemon_state()
        .map(|record| pid_alive(record.pid) && pid_is_wireguard_daemon(record.pid))
        .unwrap_or(false)
}

/// Print sanitized WireGuard status when a daemon state file exists.
pub fn print_status_if_present() -> Result<bool> {
    let Some(record) = read_daemon_state() else {
        return Ok(false);
    };
    let alive = pid_alive(record.pid) && pid_is_wireguard_daemon(record.pid);
    println!(
        "gateway: {}",
        if alive {
            record.health.as_str()
        } else {
            "stale"
        }
    );
    println!(
        "  transport wireguard  instance {}  pid {}  UDP {:?}",
        record.instance_id, record.pid, record.listen_addr
    );
    println!(
        "  peers {}  tcp active {} accepted {} completed {} dropped {}",
        record.peers.len(),
        record.tcp_active,
        record.tcp_accepted,
        record.tcp_completed,
        record.tcp_dropped
    );
    println!(
        "  dns queries {} failures {}  rejected packets {}  ipv6 dropped {}",
        record.dns_queries, record.dns_failures, record.rejected_packets, record.ipv6_dropped
    );
    if !alive {
        println!("  stale state: WireGuard daemon is not running");
    }
    if let Some(error) = &record.last_error {
        println!("  error: {error}");
    }
    Ok(true)
}
