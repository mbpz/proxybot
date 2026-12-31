//! Detached process wrapper for the opt-in Rust-native WireGuard transport.
//!
//! The child owns the real `WireGuardTransport`; this module only persists
//! sanitized status (no private keys), handles SIGTERM, and offers explicit
//! start/stop/status for `gateway --transport wireguard`.

use crate::gateway::transport::{
    GatewayHealth, GatewayTransport, PeerContext, TrafficObservability, TrafficPolicy,
    WireGuardOptions, WireGuardTransport,
};
use crate::gateway::wireguard_runtime::WireGuardRuntimeStatus;
use anyhow::{bail, Context, Result};
use proxybot_core::FlowEvidenceSnapshot;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static DAEMON_STOP: AtomicBool = AtomicBool::new(false);
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn default_state_dir() -> PathBuf {
    crate::platform::data_dir().join("wireguard-daemon")
}

fn state_dir_for(profile_data_dir: &Path) -> PathBuf {
    profile_data_dir.join("wireguard-daemon")
}

fn handoff_file_for(profile_data_dir: &Path) -> PathBuf {
    // Matches handoff::DEFAULT_HANDOFF_KEY_FILE_NAME; passed explicitly to the
    // daemon child so a parent PROXYBOT_HANDOFF_KEY_FILE cannot redirect it.
    profile_data_dir.join("gateway-handoff.json")
}

fn state_path_in(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn log_path_in(dir: &Path) -> PathBuf {
    dir.join("daemon.log")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonState {
    pub pid: u32,
    #[serde(default)]
    pub pid_command: String,
    #[serde(default)]
    pub pid_started: String,
    pub instance_id: String,
    #[serde(default)]
    pub started_at_ms: i64,
    pub transport: String,
    pub listen_addr: Option<SocketAddr>,
    pub health: String,
    pub server_public_key: String,
    pub peers: Vec<PeerContext>,
    #[serde(default)]
    pub policy: TrafficPolicy,
    #[serde(default)]
    pub traffic: TrafficObservability,
    #[serde(default)]
    pub flow_evidence: FlowEvidenceSnapshot,
    pub tcp_active: usize,
    pub tcp_accepted: u64,
    pub tcp_completed: u64,
    pub tcp_dropped: u64,
    #[serde(default)]
    pub http_captured: u64,
    #[serde(default)]
    pub https_captured: u64,
    pub dns_queries: u64,
    #[serde(default)]
    pub dns_relayed: u64,
    pub dns_failures: u64,
    pub rejected_packets: u64,
    pub ipv6_dropped: u64,
    #[serde(default)]
    pub udp_blocked: u64,
    #[serde(default)]
    pub quic_blocked: u64,
    #[serde(default)]
    pub other_dropped: u64,
    pub unsupported_protocol_dropped: u64,
    pub last_error: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone)]
pub struct DaemonOptions {
    pub state: PathBuf,
    pub handoff: SocketAddr,
    pub dns_upstream: SocketAddr,
    pub bind: IpAddr,
    pub block_quic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireGuardStartOutcome {
    pub instance_id: String,
    pub pid: u32,
    pub listen_addr: Option<SocketAddr>,
    pub peers: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireGuardStopOutcome {
    NotRunning,
    StaleOrUnowned,
    Stopped,
}

#[derive(Debug, Clone)]
pub struct WireGuardDaemonStatus {
    pub state: DaemonState,
    pub alive: bool,
}

fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn validate_private_dir(dir: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(dir)
        .with_context(|| format!("stat private WireGuard daemon directory {}", dir.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        bail!(
            "WireGuard daemon state path must be a real directory, not a symlink/file: {}",
            dir.display()
        );
    }
    if metadata.uid() != current_uid() {
        bail!(
            "WireGuard daemon state directory is not owned by the current user: {}",
            dir.display()
        );
    }
    let mode = metadata.permissions().mode() & 0o777;
    if mode != 0o700 {
        bail!(
            "WireGuard daemon state directory must have mode 0700, got 0{:o}: {}",
            mode,
            dir.display()
        );
    }
    Ok(())
}

/// Create or tighten the user-private state directory (0700, current owner,
/// never a symlink). Existing directories with an insecure mode are repaired;
/// symlinks, non-directories and foreign-owned directories are rejected.
fn ensure_private_state_dir(dir: &Path) -> Result<()> {
    if let Some(parent) = dir.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent for {}", dir.display()))?;
    }
    match fs::symlink_metadata(dir) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                bail!(
                    "refusing WireGuard daemon state path that is a symlink/file: {}",
                    dir.display()
                );
            }
            if metadata.uid() != current_uid() {
                bail!(
                    "refusing WireGuard daemon state directory owned by another user: {}",
                    dir.display()
                );
            }
            if metadata.permissions().mode() & 0o777 != 0o700 {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                    .with_context(|| format!("tighten {}", dir.display()))?;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = fs::DirBuilder::new();
            builder.mode(0o700);
            builder
                .create(dir)
                .with_context(|| format!("create private {}", dir.display()))?;
        }
        Err(error) => {
            return Err(error).with_context(|| format!("inspect {}", dir.display()));
        }
    }
    validate_private_dir(dir)
}

fn validate_private_file_metadata(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)
        .with_context(|| format!("stat private WireGuard daemon file {}", path.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        bail!(
            "WireGuard daemon file must be a regular file, not a symlink/directory: {}",
            path.display()
        );
    }
    if metadata.uid() != current_uid() {
        bail!(
            "WireGuard daemon file is not owned by the current user: {}",
            path.display()
        );
    }
    let mode = metadata.permissions().mode() & 0o777;
    if mode != 0o600 {
        bail!(
            "WireGuard daemon file has insecure mode 0{:o}: {}",
            mode,
            path.display()
        );
    }
    Ok(())
}

fn open_private_file(path: &Path, append: bool) -> Result<File> {
    let Some(parent) = path.parent() else {
        bail!(
            "private WireGuard daemon file has no parent: {}",
            path.display()
        );
    };
    validate_private_dir(parent)?;
    match fs::symlink_metadata(path) {
        Ok(_) => validate_private_file_metadata(path)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("inspect {}", path.display())),
    }
    let mut options = OpenOptions::new();
    options.create(true).write(true);
    if append {
        options.append(true);
    } else {
        options.truncate(true);
    }
    options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let file = options
        .open(path)
        .with_context(|| format!("open private {}", path.display()))?;
    let metadata = file
        .metadata()
        .with_context(|| format!("stat {}", path.display()))?;
    if metadata.uid() != current_uid() {
        bail!("private daemon file owner changed: {}", path.display());
    }
    if metadata.permissions().mode() & 0o777 != 0o600 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("tighten {}", path.display()))?;
    }
    Ok(file)
}

fn write_daemon_state_at(dir: &Path, state: &DaemonState) -> Result<()> {
    ensure_private_state_dir(dir)?;
    let state_path = state_path_in(dir);
    match fs::symlink_metadata(&state_path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                bail!(
                    "refusing to replace WireGuard daemon state through a symlink/file: {}",
                    state_path.display()
                );
            }
            if metadata.uid() != current_uid() {
                bail!(
                    "refusing to replace WireGuard daemon state owned by another user: {}",
                    state_path.display()
                );
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("inspect {}", state_path.display()));
        }
    }
    let temporary = dir.join(format!(
        ".state-{}-{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let data = serde_json::to_vec_pretty(state)?;
    let result = (|| -> Result<()> {
        let mut file = open_private_file(&temporary, false)?;
        file.write_all(&data)?;
        file.sync_all().context("sync WireGuard daemon state")?;
        drop(file);
        fs::rename(&temporary, &state_path)
            .with_context(|| format!("replace WireGuard daemon state {}", state_path.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn read_daemon_state_at(dir: &Path) -> Option<DaemonState> {
    validate_private_dir(dir).ok()?;
    let path = state_path_in(dir);
    validate_private_file_metadata(&path).ok()?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .ok()?;
    let mut text = String::new();
    file.read_to_string(&mut text).ok()?;
    serde_json::from_str(&text).ok()
}

fn read_log_at(dir: &Path) -> String {
    if validate_private_dir(dir).is_err() {
        return String::new();
    }
    let path = log_path_in(dir);
    if validate_private_file_metadata(&path).is_err() {
        return String::new();
    }
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
    else {
        return String::new();
    };
    let mut text = String::new();
    let _ = file.read_to_string(&mut text);
    text
}

fn ps_field(pid: u32, field: &str) -> Option<String> {
    let mut command = Command::new("ps");
    command.args(["-p", &pid.to_string(), "-o", field]);
    crate::platform::configure_ps_command(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

fn capture_process_identity(pid: u32) -> Result<(String, String)> {
    let command = ps_field(pid, "command=")
        .with_context(|| format!("capture canonical command for pid {pid}"))?;
    let started = ps_field(pid, "lstart=")
        .with_context(|| format!("capture canonical start time for pid {pid}"))?;
    Ok((command, started))
}

fn ownership_matches(record: &DaemonState, observed_command: &str, observed_started: &str) -> bool {
    !record.pid_command.is_empty()
        && !record.pid_started.is_empty()
        && record.pid_command == observed_command
        && record.pid_started == observed_started
}

fn pid_alive(pid: u32) -> bool {
    pid > 0 && unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

/// Ownership is exact canonical command + start-time equality captured from
/// `ps`, not just a substring match. PID reuse cannot satisfy both fields.
fn daemon_owned(record: &DaemonState) -> bool {
    if !pid_alive(record.pid) {
        return false;
    }
    let Some(command) = ps_field(record.pid, "command=") else {
        return false;
    };
    let Some(started) = ps_field(record.pid, "lstart=") else {
        return false;
    };
    ownership_matches(record, &command, &started) && command.contains("wireguard-daemon")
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

fn daemon_state_from_runtime(
    status: &WireGuardRuntimeStatus,
    pid: u32,
    pid_command: &str,
    pid_started: &str,
) -> DaemonState {
    // Daemon state is persisted every 250 ms for status polling. Keep only the
    // aggregate evidence there; per-flow endpoint metadata remains in the
    // runtime's bounded memory snapshot and is never serialized to disk.
    let mut flow_evidence = status.flow_evidence.clone();
    flow_evidence.records.clear();
    DaemonState {
        pid,
        pid_command: pid_command.to_string(),
        pid_started: pid_started.to_string(),
        instance_id: status.instance_id.clone(),
        started_at_ms: status.started_at_ms,
        transport: "wireguard".into(),
        listen_addr: status.listen_addr,
        health: health_label(status.health).into(),
        server_public_key: status.server_public_key.clone(),
        peers: status
            .peers
            .iter()
            .map(|peer| peer.context.clone())
            .collect(),
        policy: status.policy,
        traffic: status.traffic_observability(),
        flow_evidence,
        tcp_active: status.tcp_active,
        tcp_accepted: status.tcp_accepted,
        tcp_completed: status.tcp_completed,
        tcp_dropped: status.tcp_dropped,
        http_captured: status.http_captured,
        https_captured: status.https_captured,
        dns_queries: status.dns_queries,
        dns_relayed: status.dns_relayed,
        dns_failures: status.dns_failures,
        rejected_packets: status.rejected_packets,
        ipv6_dropped: status.ipv6_dropped,
        udp_blocked: status.udp_blocked,
        quic_blocked: status.quic_blocked,
        other_dropped: status.other_dropped,
        unsupported_protocol_dropped: status.unsupported_protocol_dropped,
        last_error: status.last_error.clone(),
        updated_at_ms: now_ms(),
    }
}

/// The shared handoff key must live in an owner-only, non-symlink directory.
/// The file itself is written atomically with mode 0600 by HandoffSigner.
fn ensure_handoff_parent(path: &Path) -> Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| anyhow::anyhow!("handoff key path has no parent"))?;
    fs::create_dir_all(parent)
        .with_context(|| format!("create handoff key directory {}", parent.display()))?;
    let metadata = fs::symlink_metadata(parent)
        .with_context(|| format!("inspect handoff key directory {}", parent.display()))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        bail!(
            "handoff key directory must be a real directory: {}",
            parent.display()
        );
    }
    if metadata.uid() != current_uid() {
        bail!(
            "handoff key directory is not owned by the current user: {}",
            parent.display()
        );
    }
    if metadata.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("tighten handoff key directory {}", parent.display()))?;
    }
    Ok(())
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
pub fn run_daemon(args: DaemonOptions) -> Result<()> {
    install_signal_handlers();
    let dir = default_state_dir();
    ensure_private_state_dir(&dir)?;
    let options = WireGuardOptions {
        state_path: args.state,
        bind_ip: args.bind,
        listen_port: None,
        handoff_addr: args.handoff,
        dns_upstream: Some(args.dns_upstream),
        max_peers: 128,
        max_tcp_connections: 64,
    };
    let handoff_file = crate::gateway::handoff::default_handoff_file_path();
    ensure_handoff_parent(&handoff_file)?;
    let handoff_instance = format!("wg-handoff-{}-{}", now_ms(), std::process::id());
    let generation = now_ms().max(1) as u64;
    let network = format!("wireguard/{}", crate::platform::lan_ip());
    let signer = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
        &handoff_instance,
        generation,
        network,
    )
    .map_err(|error| anyhow::anyhow!("generate WireGuard handoff signer: {error}"))?;
    signer
        .write_key_file(&handoff_file, None)
        .map_err(|error| anyhow::anyhow!("write WireGuard handoff key file: {error}"))?;
    let handoff = Arc::new(
        crate::gateway::wireguard_runtime::LocalTransparentHandoff::with_signer(
            args.handoff,
            Arc::new(signer),
        ),
    );
    let transport = WireGuardTransport::with_handoff(options, handoff);
    if let Err(error) = transport.start(&TrafficPolicy::new(args.block_quic)) {
        let _ = crate::gateway::handoff::remove_handoff_file_if_instance(
            &handoff_file,
            &handoff_instance,
        );
        return Err(error);
    }
    let pid = std::process::id();
    let (pid_command, pid_started) = capture_process_identity(pid)?;
    let mut last_write = Instant::now() - Duration::from_secs(1);
    while !DAEMON_STOP.load(Ordering::Relaxed) {
        if last_write.elapsed() >= Duration::from_millis(250) {
            if let Some(status) = transport.runtime_status() {
                if let Err(error) = write_daemon_state_at(
                    &dir,
                    &daemon_state_from_runtime(&status, pid, &pid_command, &pid_started),
                ) {
                    tracing::error!(%error, "gateway wireguard-daemon: write state");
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
    let _ =
        crate::gateway::handoff::remove_handoff_file_if_instance(&handoff_file, &handoff_instance);
    let _ = fs::remove_file(state_path_in(&dir));
    result
}

/// Build the detached daemon child Command with an explicitly injected
/// host/sidecar executable. Exposed for unit tests to verify the program path
/// and CLI-compatible argv without spawning a process.
pub fn daemon_command(
    host_program: &Path,
    options: &WireGuardOptions,
    block_quic: bool,
) -> Command {
    let dns = options
        .dns_upstream
        .unwrap_or_else(|| SocketAddr::from(([1, 1, 1, 1], 53)));
    let mut command = Command::new(host_program);
    command
        .args(["gateway", "wireguard-daemon", "--state"])
        .arg(&options.state_path)
        .args(["--handoff", &options.handoff_addr.to_string()])
        .args(["--dns-upstream", &dns.to_string()])
        .args(["--bind", &options.bind_ip.to_string()]);
    if block_quic {
        command.arg("--block-quic");
    }
    command
}

/// Variant for a host adapter that has already resolved the profile data
/// directory. The child receives the same explicit directory for its private
/// daemon state/log directory and handoff key, never relying on ambient env
/// inherited from the Desktop process.
fn daemon_command_in_profile(
    host_program: &Path,
    options: &WireGuardOptions,
    block_quic: bool,
    profile_data_dir: &Path,
) -> Command {
    let mut command = daemon_command(host_program, options, block_quic);
    command.env("PROXYBOT_DATA_DIR", profile_data_dir);
    command.env(
        "PROXYBOT_HANDOFF_KEY_FILE",
        handoff_file_for(profile_data_dir),
    );
    command
}

/// Start the opt-in WireGuard backend as a detached child process using the
/// injected host/sidecar executable.
pub fn start_detached(
    host_program: &Path,
    options: WireGuardOptions,
    policy: &TrafficPolicy,
) -> Result<WireGuardStartOutcome> {
    start_detached_with_profile(host_program, options, policy, None)
}

/// Start the detached daemon rooted at a caller-resolved profile data
/// directory. State, logs and the handoff key are all confined to that profile.
pub fn start_detached_in_profile(
    host_program: &Path,
    options: WireGuardOptions,
    policy: &TrafficPolicy,
    profile_data_dir: &Path,
) -> Result<WireGuardStartOutcome> {
    if profile_data_dir.as_os_str().is_empty() {
        bail!("profile data directory is required for WireGuard daemon start");
    }
    start_detached_with_profile(host_program, options, policy, Some(profile_data_dir))
}

fn start_detached_with_profile(
    host_program: &Path,
    options: WireGuardOptions,
    policy: &TrafficPolicy,
    profile_data_dir: Option<&Path>,
) -> Result<WireGuardStartOutcome> {
    if host_program.as_os_str().is_empty() {
        bail!("gateway host program path is required (inject CLI sidecar executable)");
    }
    // Same host-wide transition gate as the sing-box start path: concurrent
    // starts across both backends fail fast while one start is spawning and
    // waiting for readiness. The child daemon takes the durable backend lease
    // in `WireGuardTransport::start` before binding its UDP socket.
    let _start_gate = crate::gateway::lease::acquire_transition().map_err(|error| match error {
        crate::gateway::lease::LeaseError::Busy { .. } => {
            anyhow::anyhow!("another gateway start is already in progress")
        }
        other => anyhow::anyhow!("{other}"),
    })?;
    let preflight_transport = WireGuardTransport::new(options.clone());
    let report = preflight_transport.preflight(policy)?;
    if !report.ready {
        bail!("{}", report.issues.join("; "));
    }
    let dir = profile_data_dir
        .map(state_dir_for)
        .unwrap_or_else(default_state_dir);
    ensure_private_state_dir(&dir).context("prepare private WireGuard daemon state directory")?;
    if let Some(existing) = read_daemon_state_at(&dir) {
        if daemon_owned(&existing) {
            bail!(
                "WireGuard gateway is already running (pid {})",
                existing.pid
            );
        }
        let _ = fs::remove_file(state_path_in(&dir));
    }
    let log =
        open_private_file(&log_path_in(&dir), true).context("open private WireGuard daemon log")?;
    let log_err = log.try_clone().context("clone WireGuard daemon log")?;
    let mut command = match profile_data_dir {
        Some(profile) => {
            daemon_command_in_profile(host_program, &options, policy.block_quic, profile)
        }
        None => daemon_command(host_program, &options, policy.block_quic),
    };
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .process_group(0)
        .spawn()
        .context("spawn WireGuard gateway daemon")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(record) = read_daemon_state_at(&dir) {
            if record.pid == child.id() && record.health == "running" && daemon_owned(&record) {
                return Ok(WireGuardStartOutcome {
                    instance_id: record.instance_id,
                    pid: record.pid,
                    listen_addr: record.listen_addr,
                    peers: record.peers.len(),
                });
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let log = read_log_at(&dir);
            bail!(
                "WireGuard gateway daemon exited before becoming ready ({status}); see {}:\n{}",
                log_path_in(&dir).display(),
                log.lines().rev().take(10).collect::<Vec<_>>().join("\n")
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_file(state_path_in(&dir));
    let log = read_log_at(&dir);
    bail!(
        "WireGuard gateway did not become ready; see {}:\n{}",
        log_path_in(&dir).display(),
        log.lines().rev().take(10).collect::<Vec<_>>().join("\n")
    )
}

fn stop_detached_in(dir: &Path) -> Result<WireGuardStopOutcome> {
    let Some(record) = read_daemon_state_at(dir) else {
        return Ok(WireGuardStopOutcome::NotRunning);
    };
    if !daemon_owned(&record) {
        let _ = fs::remove_file(state_path_in(dir));
        return Ok(WireGuardStopOutcome::StaleOrUnowned);
    }
    unsafe {
        libc::kill(record.pid as libc::pid_t, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && daemon_owned(&record) {
        thread::sleep(Duration::from_millis(100));
    }
    if daemon_owned(&record) {
        // Revalidate exact canonical identity immediately before force-kill.
        unsafe {
            libc::kill(record.pid as libc::pid_t, libc::SIGKILL);
        }
        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < kill_deadline && daemon_owned(&record) {
            thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = fs::remove_file(state_path_in(dir));
    Ok(WireGuardStopOutcome::Stopped)
}

/// Stop the owned WireGuard daemon if its private state file names a live
/// process with matching canonical command + start time. A stale or unowned
/// record is removed without signalling any process.
pub fn stop_detached() -> Result<WireGuardStopOutcome> {
    stop_detached_in(&default_state_dir())
}

/// Stop only the daemon recorded in the caller-resolved profile data
/// directory. Other profiles and the default profile are never inspected or
/// signalled.
pub fn stop_detached_in_profile(profile_data_dir: &Path) -> Result<WireGuardStopOutcome> {
    if profile_data_dir.as_os_str().is_empty() {
        bail!("profile data directory is required for WireGuard daemon stop");
    }
    stop_detached_in(&state_dir_for(profile_data_dir))
}

/// True when the private sanitized state file names a live owned daemon.
pub fn is_running() -> bool {
    read_daemon_state_at(&default_state_dir())
        .map(|record| daemon_owned(&record))
        .unwrap_or(false)
}

/// Profile-scoped variant for callers that resolved a profile data directory.
pub fn is_running_in_profile(profile_data_dir: &Path) -> bool {
    read_daemon_state_at(&state_dir_for(profile_data_dir))
        .map(|record| daemon_owned(&record))
        .unwrap_or(false)
}

/// Read the sanitized daemon state for the local web UI and report whether
/// the recorded process still matches canonical command + start time.
pub(crate) fn web_state(data_dir: &Path) -> Option<(DaemonState, bool)> {
    let dir = state_dir_for(data_dir);
    let record = read_daemon_state_at(&dir)?;
    let alive = daemon_owned(&record);
    Some((record, alive))
}

/// Read the sanitized WireGuard daemon status without printing CLI text.
/// Host adapters format/display it; `None` means no state file exists.
pub fn status_if_present() -> Option<WireGuardDaemonStatus> {
    status_if_present_in_profile(&crate::platform::data_dir())
}

/// Profile-scoped sanitized status read for host adapters that resolved a
/// profile data directory.
pub fn status_if_present_in_profile(profile_data_dir: &Path) -> Option<WireGuardDaemonStatus> {
    let record = read_daemon_state_at(&state_dir_for(profile_data_dir))?;
    let alive = daemon_owned(&record);
    Some(WireGuardDaemonStatus {
        state: record,
        alive,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::transport::{
        TrafficCounters, TrafficCountersStatus, TrafficHandling, TrafficInspection,
        TransportTrafficPolicy,
    };
    use std::time::Duration;

    #[test]
    fn daemon_command_uses_injected_host_program_and_preserves_argv() {
        let program = Path::new("/opt/proxybot/bin/runed-cli-sidecar");
        let options = WireGuardOptions {
            state_path: PathBuf::from("/tmp/peers.json"),
            bind_ip: "127.0.0.1".parse().unwrap(),
            listen_port: None,
            handoff_addr: "127.0.0.1:8089".parse().unwrap(),
            dns_upstream: Some("9.9.9.9:53".parse().unwrap()),
            max_peers: 8,
            max_tcp_connections: 8,
        };
        let cmd = daemon_command(program, &options, true);
        assert_eq!(cmd.get_program(), "/opt/proxybot/bin/runed-cli-sidecar");
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "gateway",
                "wireguard-daemon",
                "--state",
                "/tmp/peers.json",
                "--handoff",
                "127.0.0.1:8089",
                "--dns-upstream",
                "9.9.9.9:53",
                "--bind",
                "127.0.0.1",
                "--block-quic",
            ]
        );
        let default_dns = WireGuardOptions {
            dns_upstream: None,
            ..options
        };
        let args: Vec<String> = daemon_command(program, &default_dns, false)
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(args.contains(&"1.1.1.1:53".to_string()));
        assert!(!args.contains(&"--block-quic".to_string()));
        assert!(!args.iter().any(|arg| arg.contains("proxybot-min")));
    }

    #[test]
    fn start_detached_rejects_missing_host_program_injection() {
        let options = WireGuardOptions {
            state_path: PathBuf::from("/tmp/peers.json"),
            bind_ip: "127.0.0.1".parse().unwrap(),
            listen_port: None,
            handoff_addr: "127.0.0.1:8089".parse().unwrap(),
            dns_upstream: None,
            max_peers: 8,
            max_tcp_connections: 8,
        };
        let err = start_detached(Path::new(""), options, &TrafficPolicy::default()).unwrap_err();
        assert!(
            err.to_string()
                .contains("gateway host program path is required"),
            "unexpected error: {err:#}"
        );
    }

    #[test]
    fn start_detached_fails_fast_when_another_start_transition_is_active() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let gate = crate::gateway::lease::acquire_transition().expect("test transition gate");
        let options = WireGuardOptions {
            state_path: PathBuf::from("/tmp/peers.json"),
            bind_ip: "127.0.0.1".parse().unwrap(),
            listen_port: None,
            handoff_addr: "127.0.0.1:8089".parse().unwrap(),
            dns_upstream: None,
            max_peers: 8,
            max_tcp_connections: 8,
        };
        let err =
            start_detached(Path::new("/bin/true"), options, &TrafficPolicy::default()).unwrap_err();
        assert!(
            err.to_string()
                .contains("another gateway start is already in progress"),
            "unexpected error: {err:#}"
        );
        drop(gate);
    }

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-wg-daemon-{}-{}",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn dummy_state(pid: u32, command: &str, started: &str) -> DaemonState {
        DaemonState {
            pid,
            pid_command: command.into(),
            pid_started: started.into(),
            instance_id: "test".into(),
            started_at_ms: 0,
            transport: "wireguard".into(),
            listen_addr: None,
            health: "running".into(),
            server_public_key: String::new(),
            peers: Vec::new(),
            policy: TrafficPolicy::default(),
            traffic: TrafficObservability::default(),
            flow_evidence: FlowEvidenceSnapshot::unavailable(),
            tcp_active: 0,
            tcp_accepted: 0,
            tcp_completed: 0,
            tcp_dropped: 0,
            http_captured: 0,
            https_captured: 0,
            dns_queries: 0,
            dns_relayed: 0,
            dns_failures: 0,
            rejected_packets: 0,
            ipv6_dropped: 0,
            udp_blocked: 0,
            quic_blocked: 0,
            other_dropped: 0,
            unsupported_protocol_dropped: 0,
            last_error: None,
            updated_at_ms: 0,
        }
    }

    #[test]
    fn private_state_dir_and_files_are_owner_only_and_reject_symlinks() {
        let root = TestDir::new();
        let dir = root.path.join("wireguard-daemon");
        ensure_private_state_dir(&dir).unwrap();
        let metadata = fs::symlink_metadata(&dir).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(metadata.uid(), current_uid());
        assert!(!metadata.file_type().is_symlink());

        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_state_dir(&dir).unwrap();
        assert_eq!(
            fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );

        let state = dummy_state(
            12345,
            "proxybot gateway wireguard-daemon",
            "Thu Jan 1 00:00:00 2026",
        );
        write_daemon_state_at(&dir, &state).unwrap();
        let state_file = state_path_in(&dir);
        assert_eq!(
            fs::symlink_metadata(&state_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(read_daemon_state_at(&dir).unwrap().pid, 12345);
        let mut log = open_private_file(&log_path_in(&dir), true).unwrap();
        log.write_all(b"private-log").unwrap();
        assert_eq!(
            fs::symlink_metadata(log_path_in(&dir))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        let symlink_root = TestDir::new();
        let target = symlink_root.path.join("target");
        fs::create_dir(&target).unwrap();
        let link = symlink_root.path.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(ensure_private_state_dir(&link).is_err());
        assert!(write_daemon_state_at(&link, &state).is_err());
        assert!(read_daemon_state_at(&link).is_none());

        let file_root = TestDir::new();
        let file_dir = file_root.path.join("daemon");
        ensure_private_state_dir(&file_dir).unwrap();
        let other = file_root.path.join("elsewhere");
        fs::write(&other, b"x").unwrap();
        std::os::unix::fs::symlink(&other, state_path_in(&file_dir)).unwrap();
        assert!(write_daemon_state_at(&file_dir, &state).is_err());
        assert!(read_daemon_state_at(&file_dir).is_none());
    }

    #[test]
    fn ownership_requires_exact_canonical_command_and_start_time() {
        let record = dummy_state(
            12345,
            "/tmp/proxybot gateway wireguard-daemon --state /tmp/peers.json",
            "Thu Jan 1 00:00:00 2026",
        );
        assert!(ownership_matches(
            &record,
            &record.pid_command,
            &record.pid_started
        ));
        assert!(!ownership_matches(
            &record,
            "/tmp/proxybot gateway wireguard-daemon --state /tmp/other.json",
            &record.pid_started
        ));
        assert!(!ownership_matches(
            &record,
            &record.pid_command,
            "Thu Jan 1 00:00:01 2026"
        ));
        let mut empty = record.clone();
        empty.pid_command.clear();
        assert!(!ownership_matches(
            &empty,
            &empty.pid_command,
            &empty.pid_started
        ));
    }

    #[test]
    fn stop_does_not_signal_a_reused_or_foreign_pid() {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (command, started) = capture_process_identity(pid).unwrap();
        assert!(!command.is_empty());
        assert!(!started.is_empty());
        let root = TestDir::new();
        let dir = root.path.join("wireguard-daemon");
        ensure_private_state_dir(&dir).unwrap();
        // Wrong start token on a real live PID: ownership must fail and stop
        // must remove the stale record without signalling the process.
        let mut record = dummy_state(pid, &command, "Thu Jan 1 00:00:00 1970");
        record.pid_started = "Thu Jan 1 00:00:00 1970".into();
        write_daemon_state_at(&dir, &record).unwrap();
        assert!(!daemon_owned(&record));
        assert_eq!(
            stop_detached_in(&dir).unwrap(),
            WireGuardStopOutcome::StaleOrUnowned
        );
        thread::sleep(Duration::from_millis(150));
        assert!(
            child.try_wait().unwrap().is_none(),
            "foreign PID must not be signalled"
        );
        assert!(read_daemon_state_at(&dir).is_none());
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn explicit_profile_daemon_command_propagates_paths_and_keeps_legacy_command_unchanged() {
        let root = TestDir::new();
        let profile_a = root.path.join("profile-a");
        let profile_b = root.path.join("profile-b");
        let options = WireGuardOptions {
            state_path: profile_a.join("wireguard").join("peers.json"),
            bind_ip: "127.0.0.1".parse().unwrap(),
            listen_port: None,
            handoff_addr: "127.0.0.1:8089".parse().unwrap(),
            dns_upstream: None,
            max_peers: 8,
            max_tcp_connections: 8,
        };
        let program = Path::new("/opt/proxybot/bin/proxybot");
        let command = daemon_command_in_profile(program, &options, false, &profile_a);
        let envs: std::collections::HashMap<String, Option<String>> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            envs.get("PROXYBOT_DATA_DIR")
                .and_then(|value| value.as_deref()),
            profile_a.to_str()
        );
        assert_eq!(
            envs.get("PROXYBOT_HANDOFF_KEY_FILE")
                .and_then(|value| value.as_deref()),
            Some(
                profile_a
                    .join("gateway-handoff.json")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert_eq!(
            state_dir_for(&profile_a),
            profile_a.join("wireguard-daemon")
        );
        assert_eq!(
            handoff_file_for(&profile_a),
            profile_a.join("gateway-handoff.json")
        );
        assert_ne!(state_dir_for(&profile_a), state_dir_for(&profile_b));

        let legacy = daemon_command(program, &options, false);
        let legacy_env_names: Vec<String> = legacy
            .get_envs()
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        assert!(!legacy_env_names.contains(&"PROXYBOT_DATA_DIR".to_string()));
        assert!(!legacy_env_names.contains(&"PROXYBOT_HANDOFF_KEY_FILE".to_string()));
    }

    #[test]
    fn profile_stop_and_status_are_confined_and_never_signal_other_profiles() {
        let root = TestDir::new();
        let profile_a = root.path.join("profile-a");
        let profile_b = root.path.join("profile-b");
        let dir_a = state_dir_for(&profile_a);
        let dir_b = state_dir_for(&profile_b);
        ensure_private_state_dir(&dir_a).unwrap();
        ensure_private_state_dir(&dir_b).unwrap();

        let mut child = Command::new("sleep")
            .arg("30")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let (command, _started) = capture_process_identity(pid).unwrap();
        let mut record_a = dummy_state(pid, &command, "Thu Jan 1 00:00:00 1970");
        record_a.instance_id = "profile-a-instance".into();
        write_daemon_state_at(&dir_a, &record_a).unwrap();
        let mut record_b = dummy_state(
            54321,
            "proxybot gateway wireguard-daemon",
            "Thu Jan 1 00:00:00 1970",
        );
        record_b.instance_id = "profile-b-instance".into();
        write_daemon_state_at(&dir_b, &record_b).unwrap();

        assert_eq!(
            web_state(&profile_a).unwrap().0.instance_id,
            "profile-a-instance"
        );
        assert_eq!(
            web_state(&profile_b).unwrap().0.instance_id,
            "profile-b-instance"
        );
        assert!(!is_running_in_profile(&profile_a));
        assert!(!is_running_in_profile(&profile_b));
        assert!(status_if_present_in_profile(&profile_a).is_some());
        assert!(status_if_present_in_profile(&profile_b).is_some());

        // A stop for B only inspects/removes B's stale record; A's live
        // foreign-PID record and the sleep process remain untouched.
        assert_eq!(
            stop_detached_in_profile(&profile_b).unwrap(),
            WireGuardStopOutcome::StaleOrUnowned
        );
        assert!(!state_path_in(&dir_b).exists());
        assert!(state_path_in(&dir_a).is_file());
        thread::sleep(Duration::from_millis(150));
        assert!(child.try_wait().unwrap().is_none());

        assert_eq!(
            stop_detached_in_profile(&profile_a).unwrap(),
            WireGuardStopOutcome::StaleOrUnowned
        );
        assert!(!state_path_in(&dir_a).exists());
        thread::sleep(Duration::from_millis(150));
        assert!(child.try_wait().unwrap().is_none());
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn start_in_profile_without_peer_state_fails_before_creating_profile_state_or_handoff() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let root = TestDir::new();
        let profile = root.path.join("profile-a");
        fs::create_dir_all(&profile).unwrap();
        let options = WireGuardOptions {
            state_path: profile.join("wireguard").join("peers.json"),
            bind_ip: "127.0.0.1".parse().unwrap(),
            listen_port: Some(0),
            handoff_addr: "127.0.0.1:8089".parse().unwrap(),
            dns_upstream: None,
            max_peers: 8,
            max_tcp_connections: 8,
        };
        let error = start_detached_in_profile(
            Path::new("/bin/true"),
            options,
            &TrafficPolicy::default(),
            &profile,
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("WireGuard peer state not initialized"),
            "unexpected error: {error:#}"
        );
        assert!(!state_dir_for(&profile).exists());
        assert!(!handoff_file_for(&profile).exists());
    }

    fn explicit_traffic_state() -> DaemonState {
        let mut state = dummy_state(
            12345,
            "proxybot gateway wireguard-daemon",
            "Thu Jan 1 00:00:00 2026",
        );
        state.policy = TrafficPolicy::new(false);
        state.traffic = TrafficObservability {
            policy: TransportTrafficPolicy::wireguard(),
            counters: TrafficCounters {
                http_captured: Some(2),
                https_captured: Some(1),
                dns_queries: Some(3),
                dns_relayed: Some(2),
                dns_direct: Some(0),
                dns_failures: Some(1),
                udp_direct: Some(0),
                udp_blocked: Some(4),
                quic_direct: Some(0),
                quic_blocked: Some(2),
                ipv6_dropped: Some(1),
                other_dropped: Some(0),
                rejected_packets: Some(0),
            },
            counters_status: TrafficCountersStatus::Live,
            updated_at_ms: Some(1234),
        };
        state.http_captured = 2;
        state.https_captured = 1;
        state.flow_evidence = FlowEvidenceSnapshot {
            counters: proxybot_core::FlowEvidenceCounters {
                l3_packets: Some(7),
                l3_bytes: Some(700),
                l4_flows: Some(2),
                l4_packets: Some(6),
                l4_bytes: Some(640),
                per_class: Default::default(),
            },
            freshness: proxybot_core::EvidenceFreshness::Live,
            updated_at_ms: Some(1_234),
            ..FlowEvidenceSnapshot::default()
        };
        state
    }

    #[test]
    fn daemon_state_json_roundtrips_traffic_and_legacy_state_stays_unknown() {
        let state = explicit_traffic_state();
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"traffic\""));
        assert!(json.contains("\"policy\""));
        assert!(json.contains("\"flow_evidence\""));
        assert!(json.contains("\"updated_at_ms\":1234"));
        let parsed: DaemonState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.traffic, state.traffic);
        assert_eq!(parsed.policy, state.policy);
        assert_eq!(parsed.flow_evidence, state.flow_evidence);

        let mut legacy = serde_json::to_value(&state).unwrap();
        let object = legacy.as_object_mut().unwrap();
        object.remove("traffic");
        object.remove("policy");
        object.remove("flow_evidence");
        let legacy: DaemonState = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.traffic, TrafficObservability::default());
        assert_eq!(legacy.policy, TrafficPolicy::default());
        assert_eq!(legacy.flow_evidence, FlowEvidenceSnapshot::unavailable());
    }

    #[test]
    fn daemon_state_from_runtime_preserves_policy_counters_and_timestamp() {
        let status = WireGuardRuntimeStatus {
            health: GatewayHealth::Running,
            listen_addr: Some("127.0.0.1:12345".parse().unwrap()),
            server_public_key: "server-public-key".into(),
            peers: Vec::new(),
            instance_id: "wg-test".into(),
            started_at_ms: 10,
            last_heartbeat_at_ms: 20,
            last_error: None,
            events: Vec::new(),
            policy: TrafficPolicy::new(false),
            traffic_updated_at_ms: 30,
            flow_evidence: FlowEvidenceSnapshot {
                records: vec![proxybot_core::FlowRecord {
                    layer: proxybot_core::EvidenceLayer::L4Flow,
                    backend: Some(proxybot_core::DeviceTransport::WireGuard),
                    device_id: Some("peer-public-key".into()),
                    tuple: proxybot_core::FlowTuple {
                        ip_version: proxybot_core::IpVersion::Ipv4,
                        protocol: proxybot_core::IpProtocol::Tcp,
                        source_ip: Some("10.7.0.2".parse().unwrap()),
                        source_port: Some(40_000),
                        destination_ip: Some("198.51.100.10".parse().unwrap()),
                        destination_port: Some(443),
                    },
                    direction: proxybot_core::FlowDirection::DeviceToRemote,
                    outcome: proxybot_core::FlowOutcome::Unknown,
                    packets: Some(1),
                    bytes: Some(40),
                    started_at_ms: Some(25),
                    last_seen_at_ms: Some(25),
                    ..proxybot_core::FlowRecord::default()
                }],
                counters: proxybot_core::FlowEvidenceCounters {
                    l3_packets: Some(4),
                    ..proxybot_core::FlowEvidenceCounters::default()
                },
                freshness: proxybot_core::EvidenceFreshness::Live,
                updated_at_ms: Some(30),
                ..FlowEvidenceSnapshot::default()
            },
            http_captured: 2,
            https_captured: 1,
            dns_queries: 3,
            dns_relayed: 2,
            dns_failures: 1,
            dns_local_addr: Some("127.0.0.1:40000".parse().unwrap()),
            rejected_packets: 4,
            ipv6_dropped: 5,
            udp_blocked: 6,
            quic_blocked: 7,
            other_dropped: 8,
            unsupported_protocol_dropped: 14,
            tcp_accepted: 3,
            tcp_completed: 2,
            tcp_active: 1,
            tcp_dropped: 0,
        };
        let record = daemon_state_from_runtime(&status, 42, "cmd", "started");
        assert_eq!(record.policy, status.policy);
        assert_eq!(record.flow_evidence.counters, status.flow_evidence.counters);
        assert_eq!(
            record.flow_evidence.freshness,
            status.flow_evidence.freshness
        );
        assert_eq!(
            record.flow_evidence.updated_at_ms,
            status.flow_evidence.updated_at_ms
        );
        assert!(
            record.flow_evidence.records.is_empty(),
            "per-flow endpoint metadata must not be persisted in daemon state"
        );
        assert!(!status.flow_evidence.records.is_empty());
        assert_eq!(record.traffic.policy, TransportTrafficPolicy::wireguard());
        assert_eq!(
            record.traffic.policy.quic,
            crate::gateway::transport::TrafficPathPolicy::blocked()
        );
        assert_eq!(
            record.traffic.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_ne!(record.traffic.policy.quic.handling, TrafficHandling::Direct);
        assert_eq!(record.traffic.counters_status, TrafficCountersStatus::Live);
        assert_eq!(record.traffic.updated_at_ms, Some(30));
        assert_eq!(record.traffic.counters.http_captured, Some(2));
        assert_eq!(record.traffic.counters.https_captured, Some(1));
        assert_eq!(record.traffic.counters.dns_relayed, Some(2));
        assert_eq!(record.traffic.counters.udp_blocked, Some(6));
        assert_eq!(record.traffic.counters.quic_blocked, Some(7));
        assert_eq!(record.traffic.counters.ipv6_dropped, Some(5));
        assert_eq!(record.traffic.counters.other_dropped, Some(8));
        assert_eq!(record.traffic.counters.udp_direct, Some(0));
        assert_eq!(record.traffic.counters.quic_direct, Some(0));
        assert_eq!(record.http_captured, 2);
        assert_eq!(record.https_captured, 1);
        assert_eq!(record.quic_blocked, 7);
        assert_eq!(record.udp_blocked, 6);
    }
}
