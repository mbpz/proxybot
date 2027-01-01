//! Gateway supervisor and lifecycle.
//!
//! `gateway start` launches a detached supervisor that owns sing-box, applies
//! pf route-to rules, records exit status, and restores network state when the
//! child exits. `gateway stop` signals the supervisor; repeated stops are safe.

use crate::gateway::handoff::HandoffSigner;
use crate::gateway::singbox_config;
use crate::gateway::transport::{
    GatewayHealth, GatewayLifecycleSnapshot, GatewayRecoverySnapshot, GatewaySnapshot,
    GatewayStatus, TrafficObservability, TrafficPolicy, TransportCapabilities, TransportId,
};
use crate::gateway::tun_addresses::{
    ifconfig_ipv6_args, ipv6_pf_rules, resolve_tun, tun_exists, TUN_IPV4_LOCAL, TUN_IPV4_PEER,
    TUN_IPV6_LOCAL, TUN_IPV6_PEER,
};
use crate::gateway::tun_capture::{
    unavailable_snapshot as unavailable_flow_snapshot, TunContextResolver, TunFlowHandle,
};
use anyhow::{anyhow, bail, Context, Result};
use proxybot_core::{EvidenceFreshness, FlowEvidenceSnapshot, FlowEvidenceSummary};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ANCHOR: &str = "com.apple/proxybot-tun";
static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct State {
    instance_id: String,
    supervisor_pid: u32,
    #[serde(default)]
    supervisor_command: String,
    #[serde(default)]
    supervisor_started: String,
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
    #[serde(default)]
    previous_forwarding6: String,
    #[serde(default)]
    cidr6: String,
    #[serde(default)]
    local6: String,
    #[serde(default)]
    peer6: String,
    #[serde(default)]
    ipv6_tun_active: bool,
    #[serde(default)]
    ipv6_routing_active: bool,
    /// Reference token returned by our `pfctl -E`. Releasing this exact token
    /// restores the pre-start PF reference count without disabling a PF that
    /// was already enabled by another owner.
    #[serde(default)]
    pf_enable_token: Option<String>,
    /// Last supervisor-observed PF state. Persisted without token material in
    /// health output; old state files default to false and therefore fail safe.
    #[serde(default)]
    pf_active: bool,
    config: String,
    log_dir: String,
    #[serde(default)]
    block_quic: bool,
    #[serde(default)]
    handoff_generation: Option<u64>,
    #[serde(default)]
    handoff_file: String,
    /// Aggregate-only L3/L4 observation summary. Full per-flow records stay
    /// in bounded supervisor memory and are stripped before every write.
    #[serde(default)]
    flow_evidence: FlowEvidenceSnapshot,
    /// Capture open/read/worker failure for diagnostics. Never endpoint data.
    #[serde(default)]
    flow_capture_error: Option<String>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn set_private_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("restrict directory {}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn set_private_file(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("restrict file {}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// UID that should own the handoff key file so the unprivileged capture
/// process can read it. `sudo` normally sets SUDO_UID; launchd service mode
/// does not, so fall back to the uid of the process listening on 8088.
fn handoff_owner_uid() -> Option<u32> {
    if let Ok(uid) = std::env::var("SUDO_UID") {
        if let Ok(uid) = uid.trim().parse::<u32>() {
            return Some(uid);
        }
    }
    let lsof_output = Command::new("lsof")
        .args(["-nP", "-iTCP:8088", "-sTCP:LISTEN", "-t"])
        .output()
        .or_else(|_| {
            Command::new("/usr/sbin/lsof")
                .args(["-nP", "-iTCP:8088", "-sTCP:LISTEN", "-t"])
                .output()
        })
        .ok()?;
    if !lsof_output.status.success() {
        return None;
    }
    let output = lsof_output;
    for pid in String::from_utf8_lossy(&output.stdout).split_whitespace() {
        let ps = Command::new("ps")
            .args(["-p", pid, "-o", "uid="])
            .output()
            .ok()?;
        if !ps.status.success() {
            continue;
        }
        if let Ok(uid) = String::from_utf8_lossy(&ps.stdout).trim().parse::<u32>() {
            return Some(uid);
        }
    }
    None
}

fn remove_handoff_file_for_state(state: &State) {
    if state.handoff_file.is_empty() {
        return;
    }
    if let Err(error) = crate::gateway::handoff::remove_handoff_file_if_instance(
        Path::new(&state.handoff_file),
        &state.instance_id,
    ) {
        log_line(
            Path::new(&state.log_dir),
            "supervisor.log",
            &format!("handoff key cleanup skipped: {error}"),
        );
    }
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

fn state_json(state: &State) -> Result<Vec<u8>> {
    let mut persisted = state.clone();
    // Defense in depth: even if a caller accidentally attached an in-memory
    // snapshot to State, only the aggregate freshness/counters reach disk.
    persisted.flow_evidence.records.clear();
    Ok(serde_json::to_vec_pretty(&persisted)?)
}

fn write_state(state: &State) -> Result<()> {
    atomic_write(&state_path(), &state_json(state)?)
}

fn read_state() -> Option<State> {
    serde_json::from_str(&fs::read_to_string(state_path()).ok()?).ok()
}

/// Copy the current aggregate observation into supervisor state. Returns true
/// when freshness or the capture error changed so the caller can persist the
/// transition immediately instead of waiting for the next heartbeat.
fn sync_flow_observation(state: &mut State, flow: &TunFlowHandle, dir: &Path) -> bool {
    let previous_freshness = state.flow_evidence.freshness;
    let previous_error = state.flow_capture_error.clone();
    state.flow_evidence = flow.aggregate_snapshot();
    if let Some(error) = flow.error() {
        if state.flow_capture_error.as_deref() != Some(error.as_str()) {
            state.flow_capture_error = Some(error);
        }
    }
    let freshness_changed = state.flow_evidence.freshness != previous_freshness;
    let error_changed = state.flow_capture_error != previous_error;
    if error_changed {
        if let Some(error) = state.flow_capture_error.as_deref() {
            log_line(
                dir,
                "supervisor.log",
                &format!("flow observation unavailable: {error}"),
            );
        }
    }
    freshness_changed || error_changed
}

/// Close the observation after PF routing has been removed. A clean stop keeps
/// the last aggregate counters/freshness as stale for diagnosis; opening or
/// read failures remain unavailable and never become live or zero.
fn stop_flow_observation(state: &mut State, flow: &mut TunFlowHandle, dir: &Path) {
    state.flow_evidence = flow.stop();
    if let Some(error) = flow.error() {
        if state.flow_capture_error.as_deref() != Some(error.as_str()) {
            state.flow_capture_error = Some(error.clone());
            log_line(
                dir,
                "supervisor.log",
                &format!("flow observation stopped with error: {error}"),
            );
        }
    }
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
        crate::clock::rfc3339_millis_from_ms(crate::clock::now_ms()),
        message
    );
    append_log(&dir.join(name), line.as_bytes());
}

fn lock_path() -> PathBuf {
    state_dir().join("lock")
}

fn acquire_lock(path: &Path, message: &str) -> Result<File> {
    fs::create_dir_all(state_dir())?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)?;
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        bail!("{message}");
    }
    Ok(file)
}

fn acquire_supervisor_lock() -> Result<File> {
    acquire_lock(
        &lock_path(),
        "another gateway supervisor holds the instance lock",
    )
}

pub(crate) fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim() == "0")
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessOwnership {
    Gone,
    Owned,
    Foreign,
}

fn configure_ps_command(command: &mut Command) {
    crate::platform::configure_ps_command(command);
}

fn ps_command(pid: u32, field: &str) -> Command {
    let mut command = Command::new("ps");
    command.args(["-p", &pid.to_string(), "-o", field]);
    configure_ps_command(&mut command);
    command
}

fn pid_exists(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let result = unsafe { libc::kill(pid as libc::pid_t, 0) };
    result == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn ps_field(pid: u32, field: &str) -> Result<Option<String>> {
    let out = ps_command(pid, field).output().context("run ps")?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !pid_exists(pid) {
            return Ok(None);
        }
        bail!(
            "ps -p {pid} -o {field} failed with {}: {}",
            out.status,
            stderr.trim()
        );
    }
    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if value.is_empty() {
        if pid_exists(pid) {
            bail!("ps -p {pid} -o {field} returned no value for an existing process");
        }
        return Ok(None);
    }
    Ok(Some(value))
}

fn alive(pid: u32) -> bool {
    pid_exists(pid)
}

/// Verify that a recorded PID still carries the identity captured when the
/// supervisor wrote its state. The command + start time pair protects against
/// PID reuse; legacy state files without identity fields fall back to the
/// unique instance argument or launchd service command.
fn classify_supervisor_ownership(
    recorded_command: &str,
    recorded_started: &str,
    instance_id: &str,
    observed_command: &str,
    observed_started: Option<&str>,
) -> ProcessOwnership {
    if !recorded_command.is_empty() && observed_command != recorded_command {
        return ProcessOwnership::Foreign;
    }
    if !recorded_started.is_empty() {
        match observed_started {
            Some(started) if started == recorded_started => {}
            _ => return ProcessOwnership::Foreign,
        }
    }
    if recorded_command.is_empty() {
        // Legacy state files predate the recorded command/start identity.
        // Direct supervisors carry the unique --instance argument; launchd
        // service supervisors carry `gateway service`.
        let instance_arg = format!("--instance {instance_id}");
        let direct_match = !instance_id.is_empty() && observed_command.contains(&instance_arg);
        if !direct_match && !observed_command.contains("gateway service") {
            return ProcessOwnership::Foreign;
        }
    }
    ProcessOwnership::Owned
}

fn check_supervisor_ownership(state: &State) -> Result<ProcessOwnership> {
    let Some(command) = ps_field(state.supervisor_pid, "command=")? else {
        return Ok(ProcessOwnership::Gone);
    };
    let started = if state.supervisor_started.is_empty() {
        None
    } else {
        let Some(started) = ps_field(state.supervisor_pid, "lstart=")? else {
            return Ok(ProcessOwnership::Gone);
        };
        Some(started)
    };
    Ok(classify_supervisor_ownership(
        &state.supervisor_command,
        &state.supervisor_started,
        &state.instance_id,
        &command,
        started.as_deref(),
    ))
}

fn child_command_matches(config: &str, observed_command: &str) -> bool {
    !config.is_empty() && observed_command.contains(config)
}

fn check_child_ownership(state: &State) -> Result<ProcessOwnership> {
    let Some(pid) = state.singbox_pid else {
        return Ok(ProcessOwnership::Gone);
    };
    if state.config.is_empty() {
        bail!("state has no sing-box config path; refusing to verify pid {pid}");
    }
    let Some(command) = ps_field(pid, "command=")? else {
        return Ok(ProcessOwnership::Gone);
    };
    if child_command_matches(&state.config, &command) {
        Ok(ProcessOwnership::Owned)
    } else {
        Ok(ProcessOwnership::Foreign)
    }
}

fn signal_if_owned<F, G>(mut ownership: F, mut signal: G) -> Result<()>
where
    F: FnMut() -> Result<ProcessOwnership>,
    G: FnMut() -> Result<()>,
{
    if ownership()? != ProcessOwnership::Owned {
        return Ok(());
    }
    match signal() {
        Ok(()) => Ok(()),
        Err(error) => match ownership() {
            Ok(ProcessOwnership::Owned) => Err(error),
            Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => Ok(()),
            Err(ownership_error) => Err(ownership_error),
        },
    }
}

fn kill_pid(pid: u32, signal: &str) -> Result<()> {
    let status = Command::new("kill")
        .args([signal, &pid.to_string()])
        .status()
        .context("run kill")?;
    if !status.success() {
        bail!("kill {signal} {pid} failed with {status}");
    }
    Ok(())
}

/// Check ownership again immediately before every signal. A missing or reused
/// PID is never signalled; an owned PID whose signal fails is reported.
fn signal_owned_process(state: &State, pid: u32, signal: &str, child: bool) -> Result<()> {
    if child {
        signal_if_owned(|| check_child_ownership(state), || kill_pid(pid, signal))
    } else {
        signal_if_owned(
            || check_supervisor_ownership(state),
            || kill_pid(pid, signal),
        )
    }
}

fn terminate_state_child(state: &State) -> Result<()> {
    terminate_state_child_with(state, Duration::from_secs(5), Duration::from_secs(2))
}

fn terminate_child_sequence<F, G, H>(
    pid: u32,
    term_grace: Duration,
    kill_grace: Duration,
    mut ownership: F,
    mut signal: G,
    mut sleep: H,
) -> Result<()>
where
    F: FnMut() -> Result<ProcessOwnership>,
    G: FnMut(&str, u32) -> Result<()>,
    H: FnMut(Duration),
{
    match ownership()? {
        ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        ProcessOwnership::Owned => {}
    }
    signal("-TERM", pid)?;
    let start = std::time::Instant::now();
    while start.elapsed() < term_grace {
        match ownership()? {
            ProcessOwnership::Owned => sleep(Duration::from_millis(100)),
            ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        }
    }
    // Re-check ownership immediately before escalating: the original child may
    // have exited and the PID may already have been reused.
    match ownership()? {
        ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        ProcessOwnership::Owned => {}
    }
    signal("-KILL", pid)?;
    let start = std::time::Instant::now();
    while start.elapsed() < kill_grace {
        match ownership()? {
            ProcessOwnership::Owned => sleep(Duration::from_millis(100)),
            ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        }
    }
    if ownership()? == ProcessOwnership::Owned {
        bail!("sing-box pid {pid} is still alive and owned by this instance after SIGKILL");
    }
    Ok(())
}

fn terminate_state_child_with(
    state: &State,
    term_grace: Duration,
    kill_grace: Duration,
) -> Result<()> {
    let Some(pid) = state.singbox_pid else {
        return Ok(());
    };
    match check_child_ownership(state)? {
        ProcessOwnership::Gone => return Ok(()),
        ProcessOwnership::Foreign => {
            log_line(
                Path::new(&state.log_dir),
                "supervisor.log",
                &format!("orphan pid {pid} does not reference this instance; not signalling"),
            );
            return Ok(());
        }
        ProcessOwnership::Owned => {}
    }
    terminate_child_sequence(
        pid,
        term_grace,
        kill_grace,
        || check_child_ownership(state),
        |signal, pid| signal_owned_process(state, pid, signal, true),
        thread::sleep,
    )
}

/// Used by a failed `gateway start` to clean up the supervisor it just spawned.
fn terminate_supervisor_state(state: &State) -> Result<()> {
    let pid = state.supervisor_pid;
    match check_supervisor_ownership(state)? {
        ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        ProcessOwnership::Owned => {}
    }
    signal_owned_process(state, pid, "-TERM", false)?;
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        match check_supervisor_ownership(state)? {
            ProcessOwnership::Owned => thread::sleep(Duration::from_millis(100)),
            ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        }
    }
    match check_supervisor_ownership(state)? {
        ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        ProcessOwnership::Owned => {}
    }
    signal_owned_process(state, pid, "-KILL", false)?;
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        match check_supervisor_ownership(state)? {
            ProcessOwnership::Owned => thread::sleep(Duration::from_millis(100)),
            ProcessOwnership::Gone | ProcessOwnership::Foreign => return Ok(()),
        }
    }
    if check_supervisor_ownership(state)? == ProcessOwnership::Owned {
        bail!("supervisor pid {pid} is still alive and owned by this instance after SIGKILL");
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
    let out = Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("run {cmd}"))?;
    if !out.status.success() {
        bail!("{cmd} {} failed", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Capture stdout and stderr for tools whose diagnostics moved between the two
/// streams across OS versions (`pfctl -E` prints its enable token on stderr on
/// current macOS, while older builds printed it on stdout).
fn output_combined(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .with_context(|| format!("run {cmd}"))?;
    if !out.status.success() {
        bail!("{cmd} {} failed with {}", args.join(" "), out.status);
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(combined.trim().to_string())
}

pub(crate) fn proxyport_open() -> bool {
    TcpStream::connect_timeout(
        &"127.0.0.1:8088".parse().expect("addr"),
        Duration::from_millis(500),
    )
    .is_ok()
}

pub(crate) fn find_singbox(explicit: Option<&Path>) -> Result<PathBuf> {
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
    for candidate in [
        "/tmp/singbox-src/sing-box",
        "/opt/homebrew/bin/sing-box",
        "/usr/local/bin/sing-box",
    ] {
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

/// Side-effect-free environment checks used by
/// [`crate::gateway::transport::SingBoxTransport::preflight`]. The real `start`
/// still owns locking, stale-state reconciliation and spawn; this probe only
/// reports whether those can be attempted.
pub fn preflight_singbox(singbox: Option<&Path>) -> Result<()> {
    if !is_root() {
        bail!("gateway start requires root: sudo proxybot gateway start");
    }
    if !proxyport_open() {
        bail!("ProxyBot is not listening on 127.0.0.1:8088; start `proxybot start` first");
    }
    if crate::gateway::launchd::service_installed() {
        return Ok(());
    }
    find_singbox(singbox)?;
    Ok(())
}

fn wait_tun(tun: &str) -> Result<()> {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if Command::new("ifconfig")
            .arg(tun)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    bail!("{tun} did not appear")
}

fn parse_pf_enable_token(text: &str) -> Result<String> {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("Token :"))
        .map(str::trim)
        .filter(|token| !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .ok_or_else(|| anyhow!("pfctl -E did not return a numeric enable token"))
}

fn pf_status_enabled(text: &str) -> bool {
    text.lines()
        .find_map(|line| line.trim().strip_prefix("Status:"))
        .is_some_and(|status| status.trim_start().starts_with("Enabled"))
}

/// `pfctl -X <token>` is the only way to learn whether our enable reference
/// still exists. Recovery is retried (and may run after the supervisor already
/// released the same token), so "token invalid" / "pf not enabled" means the
/// reference is already gone and must converge instead of failing Stop forever.
fn pf_release_failure_is_already_released(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    lower.contains("token invalid") || lower.contains("pf not enabled")
}

fn pf_anchor_has_rules(output: &str) -> bool {
    output.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("pass ") || line.starts_with("block ")
    })
}

/// Check both parts of the routing contract: PF must be evaluating rules and
/// our anchor must still contain the route-to rules. TUN/sing-box alone is not
/// healthy because traffic otherwise bypasses interception.
fn pf_anchor_has_ipv6_route() -> bool {
    output("pfctl", &["-a", ANCHOR, "-sr"])
        .map(|rules| anchor_rules_have_ipv6_route(&rules))
        .unwrap_or(false)
}

fn anchor_rules_have_ipv6_route(rules: &str) -> bool {
    rules.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with("pass ") && line.contains(" inet6 ") && line.contains("route-to")
    })
}

fn pf_runtime_active_for(expect_ipv6_route: bool) -> bool {
    let enabled = output_combined("pfctl", &["-s", "info"])
        .map(|text| pf_status_enabled(&text))
        .unwrap_or(false);
    if !enabled {
        return false;
    }
    let anchor_active = output("pfctl", &["-a", ANCHOR, "-sr"])
        .map(|rules| pf_anchor_has_rules(&rules))
        .unwrap_or(false);
    anchor_active && (!expect_ipv6_route || pf_anchor_has_ipv6_route())
}

fn install_pf(state: &mut State, dir: &Path) -> Result<()> {
    let pf_conf = dir.join("pf.conf");
    let (rules, ipv6_routing_active) = gateway_pf_rules(state);
    fs::write(&pf_conf, rules)?;
    run("pfctl", &["-n", "-f", pf_conf.to_str().unwrap_or_default()])?;
    for anchor in [
        "com.apple/proxybot",
        "com.apple/proxybot-nat",
        "com.apple/proxybot-rdr",
        ANCHOR,
    ] {
        let _ = Command::new("pfctl")
            .args(["-a", anchor, "-F", "all"])
            .status();
    }
    run(
        "pfctl",
        &["-a", ANCHOR, "-f", pf_conf.to_str().unwrap_or_default()],
    )?;
    // `-E` is reference-counted. Always take our own reference even if PF was
    // already enabled, then release exactly this token during recovery. This
    // makes Stop symmetrical without turning off another owner's firewall.
    let enable_output =
        output_combined("pfctl", &["-E"]).context("enable PF for Gateway routing")?;
    state.pf_enable_token = Some(parse_pf_enable_token(&enable_output)?);
    state.pf_active = true;
    state.ipv6_routing_active = ipv6_routing_active;
    // Persist the token before changing forwarding so stale-supervisor
    // recovery can release the reference even if the next command fails.
    write_state(state)?;
    run("sysctl", &["-w", "net.inet.ip.forwarding=1"])?;
    if ipv6_routing_active {
        run("sysctl", &["-w", "net.inet6.ip6.forwarding=1"])
            .context("enable IPv6 forwarding for Gateway routing")?;
    }
    if !pf_runtime_active_for(state.ipv6_routing_active) {
        bail!("PF did not become active with the Gateway anchor after pfctl -E");
    }
    Ok(())
}

/// Build the Gateway anchor rules. IPv6 route-to is only emitted when the TUN
/// has the isolated IPv6 pair and a trusted LAN IPv6 source prefix exists.
fn gateway_pf_rules(state: &State) -> (String, bool) {
    let mut rules = format!(
        "pass in quick on {iface} inet from {cidr} to 224.0.0.0/4 keep state\n\
         pass in quick on {iface} inet from {cidr} to 255.255.255.255/32 keep state\n\
         pass in quick on {iface} route-to ({tun} {peer}) inet from {cidr} to ! {cidr} keep state\n",
        iface = state.iface,
        cidr = state.cidr,
        tun = state.tun,
        peer = state.peer
    );
    let ipv6_routing_active =
        state.ipv6_tun_active && !state.cidr6.is_empty() && !state.peer6.is_empty();
    if ipv6_routing_active {
        rules.push_str(&ipv6_pf_rules(
            &state.iface,
            &state.cidr6,
            &state.tun,
            &state.peer6,
        ));
    }
    (rules, ipv6_routing_active)
}

/// Operations used by network recovery. The trait keeps fault-injection tests
/// away from the host's real pf/sysctl state.
trait RecoveryOps {
    fn flush_anchor(&mut self, anchor: &str) -> Result<()>;
    fn read_forwarding(&mut self) -> Result<String>;
    fn write_forwarding(&mut self, value: &str) -> Result<()>;
    fn read_forwarding6(&mut self) -> Result<String> {
        Ok("0".into())
    }
    fn write_forwarding6(&mut self, _value: &str) -> Result<()> {
        Ok(())
    }
    fn release_pf(&mut self, token: &str) -> Result<()>;
}

struct RealRecoveryOps;

impl RecoveryOps for RealRecoveryOps {
    fn flush_anchor(&mut self, anchor: &str) -> Result<()> {
        run("pfctl", &["-a", anchor, "-F", "all"]).with_context(|| format!("flush anchor {anchor}"))
    }

    fn read_forwarding(&mut self) -> Result<String> {
        output("sysctl", &["-n", "net.inet.ip.forwarding"]).context("read net.inet.ip.forwarding")
    }

    fn write_forwarding(&mut self, value: &str) -> Result<()> {
        run(
            "sysctl",
            &["-w", &format!("net.inet.ip.forwarding={value}")],
        )
        .with_context(|| format!("restore forwarding to {value}"))
    }

    fn read_forwarding6(&mut self) -> Result<String> {
        output("sysctl", &["-n", "net.inet6.ip6.forwarding"])
            .context("read net.inet6.ip6.forwarding")
    }

    fn write_forwarding6(&mut self, value: &str) -> Result<()> {
        run(
            "sysctl",
            &["-w", &format!("net.inet6.ip6.forwarding={value}")],
        )
        .with_context(|| format!("restore IPv6 forwarding to {value}"))
    }

    fn release_pf(&mut self, token: &str) -> Result<()> {
        let out = Command::new("pfctl")
            .args(["-X", token])
            .output()
            .context("run pfctl -X")?;
        if out.status.success() {
            return Ok(());
        }
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if pf_release_failure_is_already_released(&combined) {
            return Ok(());
        }
        bail!("pfctl -X failed with {}: {}", out.status, combined.trim())
    }
}

fn restore_network_using(
    state: &mut State,
    dir: &Path,
    ops: &mut dyn RecoveryOps,
    injected_failure: Option<String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for anchor in [
        "com.apple/proxybot",
        "com.apple/proxybot-nat",
        "com.apple/proxybot-rdr",
        ANCHOR,
    ] {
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
    if state.ipv6_routing_active {
        match ops.read_forwarding6() {
            Ok(current) if current.trim() == "1" => {
                if state.previous_forwarding6.is_empty() {
                    failures.push("restore IPv6 forwarding: previous value missing".into());
                } else if let Err(error) = ops.write_forwarding6(&state.previous_forwarding6) {
                    failures.push(format!("restore IPv6 forwarding: {error:#}"));
                }
            }
            Ok(_) => {}
            Err(error) => failures.push(format!("read IPv6 forwarding: {error:#}")),
        }
    }
    // Only release our own PF reference. `pfctl -X <token>` decrements the
    // reference count created by our matching `pfctl -E`, so a PF that was
    // already enabled before Gateway stays enabled.
    if let Some(token) = state.pf_enable_token.clone() {
        match ops.release_pf(&token) {
            Ok(()) => {
                // The reference is gone; never persist a stale token. Kernel
                // token values can be reused by a later unrelated -E owner.
                state.pf_enable_token = None;
                state.pf_active = false;
            }
            Err(error) => {
                // Keep the token for a retry: the reference may still exist.
                failures.push(format!("release PF enable reference: {error:#}"));
            }
        }
    }
    if let Some(error) = injected_failure {
        failures.push(error);
    }
    log_line(
        dir,
        "recovery.log",
        &format!(
            "restore instance={} failures={:?}",
            state.instance_id, failures
        ),
    );
    failures
}

/// Restore only what this instance changed. Idempotent; returns all failures so
/// callers can continue independent cleanup and report every error.
fn restore_network(state: &mut State, dir: &Path) -> Vec<String> {
    let injected = if std::env::var("PROXYBOT_RECOVERY_FAIL").ok().as_deref() == Some("1") {
        Some("injected recovery failure (PROXYBOT_RECOVERY_FAIL=1)".to_string())
    } else {
        None
    };
    let mut ops = RealRecoveryOps;
    restore_network_using(state, dir, &mut ops, injected)
}

/// Legacy cleanly-stopped state may still carry a token that was already
/// released. Releasing it again during a later start could collide with a
/// reused kernel token belonging to another PF owner, so clear it first.
fn clear_stale_pf_token_for_clean_stopped_state(state: &mut State) {
    if state.state == "stopped" && state.recovery_status == "success" {
        state.pf_enable_token = None;
        state.pf_active = false;
    }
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
    log_line(
        dir,
        "supervisor.log",
        "child exceeded graceful-stop timeout; killed",
    );
    Ok(())
}

fn exit_status_fields(
    status: &std::process::ExitStatus,
) -> (Option<i32>, Option<i32>, &'static str) {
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

#[derive(Debug, Clone)]
pub struct StartOptions {
    /// Host/sidecar executable implementing `gateway supervise`
    /// (Lite injects the current proxybot executable; other hosts inject their
    /// bound CLI sidecar). The engine never resolves `current_exe` itself.
    pub host_program: PathBuf,
    pub block_quic: bool,
    pub singbox: Option<PathBuf>,
    /// `None` auto-selects a free utun (prefers `utun6`); `Some(name)` is
    /// explicit and is rejected if that interface already exists.
    pub tun: Option<String>,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayStartOutcome {
    Started {
        instance_id: String,
        supervisor_pid: u32,
        singbox_pid: Option<u32>,
        interface: String,
        lan_cidr: String,
        tun: String,
        block_quic: bool,
        log_dir: PathBuf,
        warnings: Vec<String>,
    },
    DelegatedToLaunchd {
        instance_id: Option<String>,
        warnings: Vec<String>,
    },
}

impl GatewayStartOutcome {
    pub fn instance_id(&self) -> Option<&str> {
        match self {
            Self::Started { instance_id, .. } => Some(instance_id),
            Self::DelegatedToLaunchd { instance_id, .. } => instance_id.as_deref(),
        }
    }

    pub fn warnings(&self) -> &[String] {
        match self {
            Self::Started { warnings, .. } | Self::DelegatedToLaunchd { warnings, .. } => warnings,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewayStopOutcome {
    NotRunning,
    AlreadyStopped,
    Stopped { stale_recovery: bool },
}

#[derive(Debug, Clone)]
pub enum GatewayStatusReport {
    Stopped,
    Present(Box<GatewayStatusDetails>),
}

#[derive(Debug, Clone)]
pub struct GatewayStatusDetails {
    pub display: String,
    pub state: String,
    pub instance_id: String,
    pub supervisor_pid: u32,
    pub supervisor_alive: bool,
    pub singbox_pid: Option<u32>,
    pub child_alive: bool,
    pub heartbeat_age_secs: i64,
    pub recovery_status: String,
    pub recovery_errors: Vec<String>,
    /// Aggregate-only L3/L4 observation summary; never per-flow endpoints.
    pub flow_evidence: FlowEvidenceSummary,
    pub flow_capture_error: Option<String>,
    pub policy_summary: String,
    pub counters_summary: String,
    pub tun: String,
    pub tun_present: bool,
    pub tun_addr: Option<String>,
    pub pf_active: bool,
    pub proxy_open: bool,
    pub expected_interface: String,
    pub expected_lan_ip: String,
    pub expected_cidr: String,
    pub current_network: Option<crate::gateway::pf::GatewayConfig>,
    pub network_changed: bool,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    pub exit_reason: Option<String>,
    pub launchd_service_installed: bool,
    pub log_dir: String,
}

/// Build the supervisor spawn Command using an explicitly injected host/sidecar
/// executable. Extracted so tests can verify the program path and argv without
/// resolving `current_exe` or spawning a process.
pub fn supervisor_command(
    host_program: &Path,
    instance: &str,
    singbox: &Path,
    tun: &str,
    client_ip: Option<&str>,
    devices: Option<&Path>,
    block_quic: bool,
) -> Command {
    let mut cmd = Command::new("/usr/bin/nohup");
    cmd.arg(host_program)
        .args(["gateway", "supervise", "--instance", instance, "--singbox"])
        .arg(singbox)
        .args(["--tun", tun]);
    if let Some(client_ip) = client_ip {
        cmd.args(["--client-ip", client_ip]);
    }
    if let Some(devices) = devices {
        cmd.arg("--devices").arg(devices);
    }
    if block_quic {
        cmd.arg("--block-quic");
    }
    cmd
}

pub fn start(options: StartOptions) -> Result<GatewayStartOutcome> {
    if options.host_program.as_os_str().is_empty() {
        bail!("gateway host program path is required (inject CLI sidecar executable)");
    }
    // Atomic engine-owned exclusivity: concurrent starts across both backends
    // race on the non-blocking transition gate; the running owner holds the
    // durable backend lease for its whole lifetime. State-file checks below
    // and in transport preflight are only advisory diagnostics.
    let _start_gate = crate::gateway::lease::acquire_transition().map_err(|error| match error {
        crate::gateway::lease::LeaseError::Busy { .. } => {
            anyhow!("another gateway start is already in progress")
        }
        other => anyhow!("{other}"),
    })?;
    match crate::gateway::lease::probe() {
        crate::gateway::lease::LeaseStatus::Free => {}
        crate::gateway::lease::LeaseStatus::Held { record } => {
            let holder = match record {
                Some(record) => format!(
                    "{} (owner {}, pid {})",
                    record.backend.display_label(),
                    record.owner,
                    record.pid
                ),
                None => "another Gateway backend owner".to_string(),
            };
            bail!(
                "gateway backend lease is already held by {holder}; stop it before starting {}",
                TransportId::SingBox.display_label()
            );
        }
        crate::gateway::lease::LeaseStatus::Unavailable { reason } => {
            bail!("cannot verify Gateway backend exclusivity: {reason}")
        }
    }
    if crate::gateway::wireguard_daemon::is_running() {
        bail!(
            "WireGuard gateway (Release Candidate, opt-in) is already running; stop it before starting SingBox (Beta compatibility)"
        );
    }
    if !is_root() {
        bail!("gateway start requires root: sudo proxybot gateway start");
    }
    let mut warnings = Vec::new();
    if crate::gateway::launchd::service_installed() {
        // The installed service runs with the arguments baked into its plist.
        // A delegated start therefore applies the rule preset (block_quic /
        // per-device file) only when the installed arguments already match the
        // requested options. Never silently ignore a requested preset.
        let default_policy_requested = !options.block_quic && options.devices.is_none();
        match crate::gateway::launchd::installed_service_policy() {
            Some(policy) => {
                if !policy.matches(options.block_quic, options.devices.as_deref()) {
                    bail!(
                        "launchd service is installed with a different gateway policy \
                         (block_quic={}, devices={:?}); requested block_quic={}, devices={:?}; \
                         reinstall or update the background service so the rule preset takes effect",
                        policy.block_quic,
                        policy.devices,
                        options.block_quic,
                        options.devices
                    );
                }
            }
            None if !default_policy_requested => {
                bail!(
                    "launchd service is installed but its configured policy could not be verified; \
                     refusing to start with block_quic={} / devices={:?} because the requested \
                     rule preset would not be guaranteed to apply",
                    options.block_quic,
                    options.devices
                );
            }
            None => {
                warnings.push(
                    "launchd service is installed but its configured policy could not be verified; \
                     delegating with the default policy"
                        .into(),
                );
            }
        }
        warnings
            .push("launchd service is installed; delegating to its configured arguments".into());
        let outcome = crate::gateway::launchd::start_service()?;
        return Ok(GatewayStartOutcome::DelegatedToLaunchd {
            instance_id: outcome.instance_id,
            warnings,
        });
    }
    if let Some(mut old) = read_state() {
        match check_supervisor_ownership(&old)
            .with_context(|| format!("verify recorded supervisor pid {}", old.supervisor_pid))?
        {
            ProcessOwnership::Owned => {
                bail!(
                    "gateway already running (instance {}, supervisor pid {})",
                    old.instance_id,
                    old.supervisor_pid
                );
            }
            ProcessOwnership::Foreign => {
                warnings.push(format!(
                    "recorded supervisor pid {} no longer belongs to instance {}; treating it as stale",
                    old.supervisor_pid, old.instance_id
                ));
            }
            ProcessOwnership::Gone => {}
        }
        let instance_id = old.instance_id.clone();
        clear_stale_pf_token_for_clean_stopped_state(&mut old);
        let mut errors = Vec::new();
        if let Err(error) = terminate_state_child(&old) {
            errors.push(format!("terminate sing-box: {error:#}"));
        }
        let old_log_dir = old.log_dir.clone();
        errors.extend(restore_network(&mut old, Path::new(&old_log_dir)));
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
    let tun = resolve_tun(options.tun.as_deref())?;
    let bin = find_singbox(options.singbox.as_deref())?;
    write_policy(options.block_quic);
    let instance = format!("{}-{}", now_ms(), std::process::id());
    let dir = instance_dir(&instance);
    fs::create_dir_all(&dir)?;
    let supervisor_log = File::create(dir.join("supervisor.log"))?;
    let mut cmd = supervisor_command(
        &options.host_program,
        &instance,
        &bin,
        &tun,
        options.client_ip.as_deref(),
        options.devices.as_deref(),
        options.block_quic,
    );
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
                    return Ok(GatewayStartOutcome::Started {
                        instance_id: state.instance_id,
                        supervisor_pid: state.supervisor_pid,
                        singbox_pid: state.singbox_pid,
                        interface: state.iface,
                        lan_cidr: state.cidr,
                        tun: state.tun,
                        block_quic: options.block_quic,
                        log_dir: dir,
                        warnings,
                    });
                }
                "exited" | "recovery_failed" => break,
                _ => {}
            }
        } else if let crate::gateway::lease::LeaseStatus::Held {
            record: Some(record),
        } = crate::gateway::lease::probe()
        {
            if record.backend == TransportId::WireGuard {
                last_state = "conflicting WireGuard backend holds the Gateway lease".into();
                break;
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    // Do not leave a half-started supervisor behind when start times out or
    // observes a terminal state. Verify its recorded identity before every
    // signal; the PID may have been reused after the supervisor exited.
    let mut cleanup_error = None;
    if let Some(current) = read_state() {
        match check_supervisor_ownership(&current) {
            Ok(ProcessOwnership::Owned) => {
                if let Err(error) = terminate_supervisor_state(&current) {
                    cleanup_error = Some(format!("{error:#}"));
                }
            }
            Ok(_) => {}
            Err(error) => {
                cleanup_error = Some(format!(
                    "verify supervisor pid {} identity: {error:#}",
                    current.supervisor_pid
                ));
            }
        }
    }
    let tail = crate::gateway::handoff::redact_handoff_tokens(
        &fs::read_to_string(dir.join("supervisor.log")).unwrap_or_default(),
    );
    let child_tail = crate::gateway::handoff::redact_handoff_tokens(
        &fs::read_to_string(dir.join("sing-box.log")).unwrap_or_default(),
    );
    let cleanup = cleanup_error
        .map(|error| format!("\n--- cleanup ---\n{error}"))
        .unwrap_or_default();
    bail!(
        "gateway failed to become healthy (last state: {last_state})\n--- supervisor ---\n{tail}\n--- sing-box ---\n{child_tail}{cleanup}"
    );
}

/// Resolve the policy-file path without touching the filesystem.
///
/// An explicit `PROXYBOT_DATA_DIR` always wins so an isolated test/profile
/// run never writes into the user's formal profile. Without it, Gateway still
/// runs under root with `SUDO_USER` pointing at the owning desktop user; that
/// user's formal profile remains the fallback for the normal sudo invocation.
fn policy_path_for(
    data_dir_override: Option<&std::ffi::OsStr>,
    sudo_user: Option<&str>,
) -> Option<PathBuf> {
    if let Some(dir) = data_dir_override.filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir).join("quic-policy"));
    }
    let user = sudo_user.filter(|user| !user.is_empty())?;
    Some(PathBuf::from(format!(
        "/Users/{user}/Library/Application Support/ProxyBot/quic-policy"
    )))
}

fn write_policy(block_quic: bool) {
    let data_dir_override = std::env::var_os("PROXYBOT_DATA_DIR");
    let sudo_user = std::env::var("SUDO_USER").ok();
    let Some(path) = policy_path_for(data_dir_override.as_deref(), sudo_user.as_deref()) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(path, if block_quic { "block" } else { "direct" });
}

#[derive(Debug, Clone)]
pub struct SuperviseOptions {
    pub instance: String,
    pub block_quic: bool,
    pub singbox: PathBuf,
    pub tun: String,
    pub client_ip: Option<String>,
    pub devices: Option<PathBuf>,
}

/// Load the `--devices` file exactly as `gateway supervise` does. A selected
/// scope that cannot be read or validated fails the supervisor start; it is
/// never silently replaced by the whole-device/default config.
fn load_supervise_devices(args: &SuperviseOptions) -> Result<Option<Vec<singbox_config::Device>>> {
    match args.devices.as_deref() {
        Some(path) => singbox_config::load_devices(path).map(Some),
        None => Ok(None),
    }
}

/// Build the exact sing-box config that `gateway supervise` writes for these
/// options. Kept as the single config-preparation step used by the supervisor
/// and by config/routing regression tests.
fn build_supervise_config(
    args: &SuperviseOptions,
    devices: Option<&[singbox_config::Device]>,
    handoff: &HandoffSigner,
) -> Result<serde_json::Value> {
    if let Some(devices) = devices {
        singbox_config::build_config_devices(
            "127.0.0.1:8088",
            &args.tun,
            "127.0.0.1:8089",
            args.block_quic,
            devices,
            handoff,
        )
    } else {
        singbox_config::build_config(
            "127.0.0.1:8088",
            &args.tun,
            "127.0.0.1:8089",
            args.block_quic,
            args.client_ip.as_deref(),
            handoff,
        )
    }
}

/// Run the same `sing-box check -c <config>` that `supervise` gates startup
/// on. A missing binary or a rejected config is a failed check, never success.
fn singbox_config_check(singbox: &Path, config_path: &Path) -> bool {
    Command::new(singbox)
        .args(["check", "-c", config_path.to_str().unwrap_or_default()])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn spawn_singbox_child(singbox: &Path, config_path: &Path) -> std::io::Result<Child> {
    Command::new(singbox)
        .args(["run", "-c"])
        .arg(config_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

#[derive(Debug)]
enum SingboxStartError {
    ConfigCheckFailed,
    Spawn(std::io::Error),
}

impl SingboxStartError {
    fn message(&self) -> String {
        match self {
            Self::ConfigCheckFailed => "sing-box config check failed".into(),
            Self::Spawn(error) => format!("spawn sing-box: {error}"),
        }
    }
}

/// The supervisor's startup gate: `sing-box check` must pass before
/// `sing-box run` is spawned. Failure returns an error and never launches a
/// child with an older/default config.
fn start_singbox_child(
    singbox: &Path,
    config_path: &Path,
) -> std::result::Result<Child, SingboxStartError> {
    if !singbox_config_check(singbox, config_path) {
        return Err(SingboxStartError::ConfigCheckFailed);
    }
    spawn_singbox_child(singbox, config_path).map_err(SingboxStartError::Spawn)
}

pub fn supervise(args: SuperviseOptions) -> Result<()> {
    if !is_root() {
        bail!("gateway supervise requires root");
    }
    if tun_exists(&args.tun) {
        bail!(
            "TUN interface {} already exists; refusing to reuse or modify it; \
             choose a different free --tun <name> or omit --tun to auto-select one",
            args.tun
        );
    }
    let dir = instance_dir(&args.instance);
    fs::create_dir_all(&dir)?;
    set_private_dir(&dir)?;
    let _instance_lock = acquire_supervisor_lock()?;
    // The running sing-box supervisor owns the durable host-wide backend lease
    // until it exits (including every error/cleanup path, via drop).
    let _backend_lease = crate::gateway::lease::try_acquire(
        crate::gateway::lease::LeaseRecord::new(TransportId::SingBox, "singbox-supervisor")
            .with_instance(Some(args.instance.clone())),
    )
    .map_err(|error| anyhow!("acquire Gateway backend lease: {error}"))?;
    install_signal_handlers();
    let detected = crate::gateway::pf::detect(8089)?;
    let devices = load_supervise_devices(&args)?;
    let handoff_file = crate::gateway::handoff::default_handoff_file_path();
    let handoff_generation = now_ms().max(1) as u64;
    let handoff_network = format!(
        "{}/{}/{}",
        detected.interface, detected.lan_ip, detected.lan_cidr
    );
    let handoff = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
        &args.instance,
        handoff_generation,
        handoff_network,
    )
    .context("generate gateway handoff key")?;
    let config_path = dir.join("singbox.json");
    let config_result = build_supervise_config(&args, devices.as_deref(), &handoff);
    let config = match config_result {
        Ok(config) => config,
        Err(error) => {
            let _ = crate::gateway::handoff::remove_handoff_file_if_instance(
                &handoff_file,
                &args.instance,
            );
            return Err(error);
        }
    };
    if let Err(error) = fs::write(&config_path, serde_json::to_vec_pretty(&config)?) {
        let _ =
            crate::gateway::handoff::remove_handoff_file_if_instance(&handoff_file, &args.instance);
        return Err(error).with_context(|| format!("write {}", config_path.display()));
    }
    set_private_file(&config_path)?;
    let previous_forwarding =
        output("sysctl", &["-n", "net.inet.ip.forwarding"]).unwrap_or_else(|_| "0".into());
    let previous_forwarding6 =
        output("sysctl", &["-n", "net.inet6.ip6.forwarding"]).unwrap_or_else(|_| "0".into());
    let supervisor_pid = std::process::id();
    let supervisor_command = ps_field(supervisor_pid, "command=")?
        .context("read supervisor command for ownership verification")?;
    let supervisor_started = ps_field(supervisor_pid, "lstart=")?
        .context("read supervisor start time for ownership verification")?;
    let mut state = State {
        instance_id: args.instance.clone(),
        supervisor_pid,
        supervisor_command,
        supervisor_started,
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
        peer: TUN_IPV4_PEER.into(),
        local: TUN_IPV4_LOCAL.into(),
        previous_forwarding,
        previous_forwarding6,
        cidr6: detected.lan_cidr6,
        local6: TUN_IPV6_LOCAL.into(),
        peer6: TUN_IPV6_PEER.into(),
        ipv6_tun_active: false,
        ipv6_routing_active: false,
        pf_enable_token: None,
        pf_active: false,
        config: config_path.display().to_string(),
        log_dir: dir.display().to_string(),
        block_quic: args.block_quic,
        handoff_generation: Some(handoff_generation),
        handoff_file: handoff_file.display().to_string(),
        flow_evidence: unavailable_flow_snapshot(),
        flow_capture_error: None,
    };
    if let Err(error) = handoff.write_key_file(&handoff_file, handoff_owner_uid()) {
        let _ = fs::remove_file(&handoff_file);
        return Err(error).context("write gateway handoff key file");
    }
    if let Err(error) = write_state(&state) {
        remove_handoff_file_for_state(&state);
        return Err(error);
    }
    log_line(
        &dir,
        "supervisor.log",
        &format!("supervisor start instance={}", args.instance),
    );

    let mut child = match start_singbox_child(&args.singbox, &config_path) {
        Ok(child) => child,
        Err(start_error) => {
            state.state = "exited".into();
            state.exit_reason = Some("startup_failed".into());
            state.recovery_status = "success".into();
            write_state(&state)?;
            remove_handoff_file_for_state(&state);
            match &start_error {
                SingboxStartError::ConfigCheckFailed => {
                    log_line(&dir, "supervisor.log", "sing-box config check failed");
                }
                SingboxStartError::Spawn(error) => {
                    log_line(&dir, "supervisor.log", &format!("spawn failed: {error}"));
                }
            }
            bail!("{}", start_error.message());
        }
    };
    state.singbox_pid = Some(child.id());
    write_state(&state)?;
    let log_path = Arc::new(dir.join("sing-box.log"));
    let log_lock = Arc::new(Mutex::new(()));
    for stream in [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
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
        log_line(
            &dir,
            "supervisor.log",
            &format!("TUN health check failed: {error}"),
        );
        return finish_supervisor_recovery(&mut state, &dir, errors);
    }
    // `wait_tun` only proves that an interface with this name exists. Because
    // the supervisor verified the name was free before spawning sing-box, an
    // interface that appears now is assumed to be sing-box's. If sing-box has
    // already failed (for example a concurrent process created the same name),
    // stop before writing ProxyBot addresses onto somebody else's interface.
    if let Ok(Some(status)) = child.try_wait() {
        state.exit_code = status.code();
        state.exit_reason = Some("healthcheck_failed".into());
        log_line(
            &dir,
            "supervisor.log",
            &format!(
                "sing-box exited before TUN address configuration (status {status}); \
                 refusing to reuse existing interface {}",
                args.tun
            ),
        );
        return finish_supervisor_recovery(&mut state, &dir, Vec::new());
    }
    if let Err(error) = run(
        "ifconfig",
        &[&state.tun, "inet", &state.local, &state.peer, "up"],
    ) {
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
    let ipv6_args = ifconfig_ipv6_args(&state.tun);
    let ipv6_args_ref: Vec<&str> = ipv6_args.iter().map(String::as_str).collect();
    if let Err(error) = run("ifconfig", &ipv6_args_ref) {
        if !state.cidr6.is_empty() {
            let mut errors = Vec::new();
            if let Err(error) = child.kill() {
                errors.push(format!("kill sing-box: {error:#}"));
            }
            if let Err(error) = child.wait() {
                errors.push(format!("wait for sing-box: {error:#}"));
            }
            state.exit_reason = Some("startup_failed".into());
            log_line(
                &dir,
                "supervisor.log",
                &format!("IPv6 TUN address configuration failed: {error}"),
            );
            return finish_supervisor_recovery(&mut state, &dir, errors);
        }
        log_line(
            &dir,
            "supervisor.log",
            &format!("IPv6 TUN address unavailable; IPv6 routing stays inactive: {error}"),
        );
    } else {
        state.ipv6_tun_active = true;
        log_line(
            &dir,
            "supervisor.log",
            &format!(
                "IPv6 TUN configured local={} peer={} prefix=/{}",
                state.local6,
                state.peer6,
                crate::gateway::tun_addresses::TUN_IPV6_PREFIX_LEN
            ),
        );
    }
    // Open the payload-free TUN observer after the TUN exists and has its
    // address, but before pf route-to starts steering phone traffic into it.
    // An unavailable observer is recorded honestly and does not prevent the
    // existing routing lifecycle from continuing.
    let flow_resolver =
        TunContextResolver::new(&state.cidr, args.client_ip.as_deref(), devices.as_deref())
            .with_ipv6_lan(&state.cidr6);
    let mut flow_capture = TunFlowHandle::open_pcap(&args.tun, flow_resolver);
    sync_flow_observation(&mut state, &flow_capture, &dir);
    if let Err(error) = write_state(&state) {
        log_line(
            &dir,
            "supervisor.log",
            &format!("persist flow capture start failed: {error:#}"),
        );
    }
    if let Err(error) = install_pf(&mut state, &dir) {
        flow_capture.request_stop();
        let mut errors = Vec::new();
        if let Err(error) = child.kill() {
            errors.push(format!("kill sing-box: {error:#}"));
        }
        if let Err(error) = child.wait() {
            errors.push(format!("wait for sing-box: {error:#}"));
        }
        errors.extend(restore_network(&mut state, &dir));
        // PF has been removed; close the observer afterwards so traffic
        // leaving the route-to path is still observed until that point.
        stop_flow_observation(&mut state, &mut flow_capture, &dir);
        state.exit_reason = Some("startup_failed".into());
        log_line(
            &dir,
            "supervisor.log",
            &format!("pf install failed: {error}"),
        );
        return finish_supervisor_recovery(&mut state, &dir, errors);
    }

    sync_flow_observation(&mut state, &flow_capture, &dir);
    state.state = "running".into();
    state.last_heartbeat_at = now_ms();
    state.pf_active = pf_runtime_active_for(state.ipv6_routing_active);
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
            flow_capture.request_stop();
            if let Err(error) = terminate_child(&mut child, &dir) {
                recovery_errors.push(format!("terminate sing-box: {error:#}"));
            }
            state.exit_reason = Some("supervisor_stop_requested".into());
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            flow_capture.request_stop();
            let (code, signal, reason) = exit_status_fields(&status);
            state.exit_code = code;
            state.exit_signal = signal;
            state.exit_reason = Some(reason.into());
            state.state = "recovering".into();
            sync_flow_observation(&mut state, &flow_capture, &dir);
            if let Err(error) = write_state(&state) {
                recovery_errors.push(format!("persist recovering state: {error:#}"));
            }
            log_line(
                &dir,
                "supervisor.log",
                &format!("child exited code={code:?} signal={signal:?} reason={reason}"),
            );
            break;
        }
        if last_heartbeat.elapsed() >= Duration::from_secs(2) {
            state.last_heartbeat_at = now_ms();
            state.pf_active = pf_runtime_active_for(state.ipv6_routing_active);
            sync_flow_observation(&mut state, &flow_capture, &dir);
            if !state.pf_active {
                flow_capture.request_stop();
                state.exit_reason = Some("pf_unhealthy".into());
                state.state = "recovering".into();
                log_line(
                    &dir,
                    "supervisor.log",
                    "PF routing became inactive; recovering Gateway network state",
                );
                if let Err(error) = terminate_child(&mut child, &dir) {
                    recovery_errors.push(format!("terminate sing-box: {error:#}"));
                }
                let _ = write_state(&state);
                break;
            }
            if let Err(error) = write_state(&state) {
                log_line(
                    &dir,
                    "supervisor.log",
                    &format!("heartbeat write failed: {error}"),
                );
            }
            last_heartbeat = std::time::Instant::now();
        }
        // Surface collector read/worker failures promptly, not only at the
        // next two-second heartbeat.
        if sync_flow_observation(&mut state, &flow_capture, &dir) {
            if let Err(error) = write_state(&state) {
                log_line(
                    &dir,
                    "supervisor.log",
                    &format!("persist flow capture transition failed: {error:#}"),
                );
            }
        }
        thread::sleep(Duration::from_millis(200));
    }

    log_line(&dir, "recovery.log", "network recovery start");
    recovery_errors.extend(restore_network(&mut state, &dir));
    stop_flow_observation(&mut state, &mut flow_capture, &dir);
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
        remove_handoff_file_for_state(state);
        log_line(
            dir,
            "supervisor.log",
            &format!(
                "supervisor exit state={} recovery={}",
                state.state, state.recovery_status
            ),
        );
        return Ok(());
    }
    state.recovery_status = "failed".into();
    state.recovery_errors = errors.clone();
    state.state = "recovery_failed".into();
    let write_result = write_state(state);
    for error in &errors {
        log_line(dir, "supervisor.log", &format!("recovery error: {error}"));
    }
    remove_handoff_file_for_state(state);
    log_line(
        dir,
        "supervisor.log",
        &format!(
            "supervisor exit state={} recovery={}",
            state.state, state.recovery_status
        ),
    );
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
    fn supervisor_ownership(&mut self, state: &State) -> Result<ProcessOwnership>;
    fn child_ownership(&mut self, state: &State) -> Result<ProcessOwnership>;
    fn terminate_child(&mut self, state: &State) -> Result<()>;
    fn signal_supervisor(&mut self, state: &State, force: bool) -> Result<()>;
    fn restore_network(&mut self, state: &mut State) -> Vec<String>;
    fn sleep(&mut self, duration: Duration);
}

struct RealStopSystem;

impl StopSystem for RealStopSystem {
    fn read_state(&mut self) -> Option<State> {
        read_state()
    }

    fn write_state(&mut self, state: &State) -> Result<()> {
        write_state(state)
    }

    fn supervisor_ownership(&mut self, state: &State) -> Result<ProcessOwnership> {
        check_supervisor_ownership(state)
    }

    fn child_ownership(&mut self, state: &State) -> Result<ProcessOwnership> {
        check_child_ownership(state)
    }

    fn terminate_child(&mut self, state: &State) -> Result<()> {
        terminate_state_child(state)
    }

    fn signal_supervisor(&mut self, state: &State, force: bool) -> Result<()> {
        let signal = if force { "-KILL" } else { "-TERM" };
        signal_owned_process(state, state.supervisor_pid, signal, false)
    }

    fn restore_network(&mut self, state: &mut State) -> Vec<String> {
        let log_dir = state.log_dir.clone();
        restore_network(state, Path::new(&log_dir))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopGate {
    NotRunning,
    Proceed,
}

/// Decide whether this `stop()` call needs root. Root callers keep the full
/// stop/recovery path unchanged. Non-root callers are a no-op only when no
/// SingBox state needs stopping/recovery; active/pending/unreadable state keeps
/// the real root error and recovery semantics.
fn stop_gate(is_root: bool, pending_singbox_state: bool) -> Result<StopGate> {
    if is_root {
        return Ok(StopGate::Proceed);
    }
    if pending_singbox_state {
        bail!("gateway stop requires root: sudo proxybot gateway stop");
    }
    Ok(StopGate::NotRunning)
}

/// True when a parsed supervisor state still needs stop/recovery, or when a
/// state file exists but cannot be parsed (conservative: root recovery owns it).
fn state_requires_stop(state: &State, supervisor_alive: bool, child_alive: bool) -> bool {
    if state.state == "stopped" && state.recovery_status == "success" {
        supervisor_alive || child_alive
    } else {
        true
    }
}

/// Read-only probe for pending SingBox supervisor state. Missing state is a
/// clean no-op; malformed/existing unreadable files are treated as pending so
/// non-root stop never hides a real recovery path.
pub fn singbox_state_pending() -> bool {
    match read_state() {
        Some(state) => state_requires_stop(
            &state,
            alive(state.supervisor_pid),
            state.singbox_pid.map(alive).unwrap_or(false),
        ),
        None => std::fs::symlink_metadata(state_path()).is_ok(),
    }
}

pub fn stop() -> Result<GatewayStopOutcome> {
    let root = is_root();
    let gate = if root {
        StopGate::Proceed
    } else {
        stop_gate(false, singbox_state_pending())?
    };
    match gate {
        StopGate::NotRunning => Ok(GatewayStopOutcome::NotRunning),
        StopGate::Proceed => {
            let mut system = RealStopSystem;
            stop_with_system(&mut system, StopTimings::default())
        }
    }
}

enum SupervisorWait {
    Exited,
    StillOwned,
    Error(String),
}

fn wait_for_supervisor_exit(
    system: &mut dyn StopSystem,
    state: &State,
    timeout: Duration,
    poll: Duration,
) -> SupervisorWait {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match system.supervisor_ownership(state) {
            Ok(ProcessOwnership::Owned) => {
                if std::time::Instant::now() >= deadline {
                    return SupervisorWait::StillOwned;
                }
                system.sleep(poll);
            }
            Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {
                return SupervisorWait::Exited
            }
            Err(error) => {
                return SupervisorWait::Error(format!(
                    "verify supervisor pid {} identity: {error:#}",
                    state.supervisor_pid
                ));
            }
        }
    }
}

fn ensure_supervisor_exited(
    system: &mut dyn StopSystem,
    state: &State,
    timings: StopTimings,
    errors: &mut Vec<String>,
) {
    match wait_for_supervisor_exit(system, state, timings.kill_grace, timings.poll) {
        SupervisorWait::Exited => {}
        SupervisorWait::Error(message) => errors.push(message),
        SupervisorWait::StillOwned => {
            if let Err(error) = system.signal_supervisor(state, true) {
                errors.push(format!(
                    "force kill supervisor {}: {error:#}",
                    state.supervisor_pid
                ));
            }
            match wait_for_supervisor_exit(system, state, timings.kill_grace, timings.poll) {
                SupervisorWait::Exited => {}
                SupervisorWait::StillOwned => errors.push(format!(
                    "supervisor pid {} is still alive after SIGKILL",
                    state.supervisor_pid
                )),
                SupervisorWait::Error(message) => errors.push(message),
            }
        }
    }
}

fn fail_stop_verification(
    system: &mut dyn StopSystem,
    state: &mut State,
    message: String,
) -> Result<GatewayStopOutcome> {
    state.state = "recovery_failed".into();
    state.recovery_status = "failed".into();
    if !state.recovery_errors.contains(&message) {
        state.recovery_errors.push(message.clone());
    }
    if let Err(error) = system.write_state(state) {
        state
            .recovery_errors
            .push(format!("persist recovery_failed state: {error:#}"));
    }
    Err(stop_failure(state))
}

/// Clean up anything still owned by the instance after the supervisor is
/// gone. Always attempts independent child cleanup and network recovery, even
/// when an earlier step already recorded an error, and never trusts a state
/// file alone to prove the recorded sing-box PID has exited.
fn cleanup_stop_state(
    system: &mut dyn StopSystem,
    state: &mut State,
    mut errors: Vec<String>,
) -> Result<GatewayStopOutcome> {
    match system.child_ownership(state) {
        Ok(ProcessOwnership::Owned) => match system.terminate_child(state) {
            Ok(()) => match system.child_ownership(state) {
                Ok(ProcessOwnership::Owned) => errors.push(format!(
                    "sing-box pid {:?} is still alive and owned by this instance after terminate",
                    state.singbox_pid
                )),
                Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {}
                Err(error) => errors.push(format!(
                    "verify sing-box pid {:?} after terminate: {error:#}",
                    state.singbox_pid
                )),
            },
            Err(error) => errors.push(format!("terminate sing-box: {error:#}")),
        },
        Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {}
        Err(error) => errors.push(format!(
            "verify sing-box pid {:?} identity: {error:#}",
            state.singbox_pid
        )),
    }
    errors.extend(system.restore_network(state));
    apply_stop_outcome(system, state, errors)
}

fn stop_with_system(
    system: &mut dyn StopSystem,
    timings: StopTimings,
) -> Result<GatewayStopOutcome> {
    let Some(mut state) = system.read_state() else {
        return Ok(GatewayStopOutcome::NotRunning);
    };
    let supervisor_owned = match system.supervisor_ownership(&state) {
        Ok(ProcessOwnership::Owned) => true,
        Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => false,
        Err(error) => {
            let message = format!(
                "verify supervisor pid {} identity: {error:#}",
                state.supervisor_pid
            );
            return fail_stop_verification(system, &mut state, message);
        }
    };
    if !supervisor_owned {
        if state.state == "stopped" && state.recovery_status == "success" {
            match system.child_ownership(&state) {
                Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {
                    return Ok(GatewayStopOutcome::AlreadyStopped);
                }
                Ok(ProcessOwnership::Owned) => {}
                Err(error) => {
                    let message = format!(
                        "verify sing-box pid {:?} identity: {error:#}",
                        state.singbox_pid
                    );
                    return fail_stop_verification(system, &mut state, message);
                }
            }
        }
        return stop_stale(system, state);
    }

    let supervisor_pid = state.supervisor_pid;
    state.state = "stopping".into();
    let mut errors = Vec::new();
    if let Err(error) = system.write_state(&state) {
        errors.push(format!("persist stopping state: {error:#}"));
    }
    if let Err(error) = system.signal_supervisor(&state, false) {
        errors.push(format!("signal supervisor {supervisor_pid}: {error:#}"));
    }

    let deadline = std::time::Instant::now() + timings.grace;
    let mut terminal: Option<State> = None;
    loop {
        if let Some(current) = system.read_state() {
            if matches!(
                current.state.as_str(),
                "exited" | "stopped" | "recovery_failed"
            ) {
                terminal = Some(current);
                break;
            }
        }
        match system.supervisor_ownership(&state) {
            Ok(ProcessOwnership::Owned) => {}
            Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => break,
            Err(error) => {
                errors.push(format!(
                    "verify supervisor pid {supervisor_pid} identity: {error:#}"
                ));
                break;
            }
        }
        if std::time::Instant::now() >= deadline {
            break;
        }
        system.sleep(timings.poll);
    }

    if let Some(mut current) = terminal {
        if current.recovery_status == "success" && current.state != "recovery_failed" {
            match wait_for_supervisor_exit(system, &current, timings.kill_grace, timings.poll) {
                SupervisorWait::Exited => {
                    // Do not trust a success state file alone: confirm the
                    // recorded sing-box PID is no longer ours before reporting
                    // a clean stop.
                    match system.child_ownership(&current) {
                        Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {
                            if current.state != "stopped" {
                                current.state = "stopped".into();
                                current.recovery_errors.clear();
                                if let Err(error) = system.write_state(&current) {
                                    bail!("gateway stopped, but failed to persist stopped state: {error:#}");
                                }
                            }
                            return Ok(GatewayStopOutcome::Stopped {
                                stale_recovery: false,
                            });
                        }
                        Ok(ProcessOwnership::Owned) => {
                            return cleanup_stop_state(system, &mut current, errors);
                        }
                        Err(error) => {
                            let mut cleanup_errors = errors;
                            cleanup_errors.push(format!(
                                "verify sing-box pid {:?} identity: {error:#}",
                                current.singbox_pid
                            ));
                            cleanup_errors.extend(system.restore_network(&mut current));
                            return apply_stop_outcome(system, &mut current, cleanup_errors);
                        }
                    }
                }
                SupervisorWait::Error(message) => {
                    return fail_stop_verification(system, &mut current, message);
                }
                SupervisorWait::StillOwned => {}
            }
        } else {
            // The supervisor reported recovery_failed. Finish the remaining
            // process cleanup and network recovery in this same stop attempt,
            // aggregate with the supervisor's diagnostics, and remain
            // retryable until every step succeeds.
            let mut wait_errors = Vec::new();
            ensure_supervisor_exited(system, &current, timings, &mut wait_errors);
            current.recovery_errors.extend(wait_errors);
            if current.recovery_errors.is_empty() {
                current
                    .recovery_errors
                    .push("supervisor reported recovery_failed".into());
            }
            let prior_errors = current.recovery_errors.clone();
            return cleanup_stop_state(system, &mut current, prior_errors);
        }
        state = current;
    }

    // Supervisor ignored TERM or died without writing a terminal state. Force
    // it down, then keep trying every independent cleanup step.
    // The supervisor may have written a newer state (for example its
    // sing-box_pid) after our last poll; use the freshest record before
    // terminating orphan processes.
    if let Some(mut latest) = system.read_state() {
        if latest.state == "recovery_failed" {
            let mut prior = latest.recovery_errors.clone();
            ensure_supervisor_exited(system, &latest, timings, &mut prior);
            if prior.is_empty() {
                prior.push("supervisor reported recovery_failed".into());
            }
            return cleanup_stop_state(system, &mut latest, prior);
        }
        state = latest;
    }
    if state.state != "stopping" {
        state.state = "stopping".into();
        if let Err(error) = system.write_state(&state) {
            errors.push(format!("persist stopping state: {error:#}"));
        }
    }
    match system.supervisor_ownership(&state) {
        Ok(ProcessOwnership::Owned) => {
            if let Err(error) = system.signal_supervisor(&state, true) {
                errors.push(format!("force kill supervisor {supervisor_pid}: {error:#}"));
            }
            match wait_for_supervisor_exit(system, &state, timings.kill_grace, timings.poll) {
                SupervisorWait::Exited => {}
                SupervisorWait::StillOwned => errors.push(format!(
                    "supervisor pid {supervisor_pid} is still alive after SIGKILL"
                )),
                SupervisorWait::Error(message) => errors.push(message),
            }
        }
        Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {}
        Err(error) => {
            errors.push(format!(
                "verify supervisor pid {supervisor_pid} identity: {error:#}"
            ));
        }
    }
    cleanup_stop_state(system, &mut state, errors)
}

fn stop_stale(system: &mut dyn StopSystem, mut state: State) -> Result<GatewayStopOutcome> {
    let mut errors = Vec::new();
    // Re-read so a supervisor that wrote a newer state (for example its
    // sing-box_pid) just before dying is cleaned up with the latest identity.
    if let Some(latest) = system.read_state() {
        state = latest;
    }
    match system.supervisor_ownership(&state) {
        Ok(ProcessOwnership::Owned) => {
            let message = format!(
                "supervisor pid {} is still running; retry stop",
                state.supervisor_pid
            );
            return fail_stop_verification(system, &mut state, message);
        }
        Ok(ProcessOwnership::Gone | ProcessOwnership::Foreign) => {}
        Err(error) => {
            errors.push(format!(
                "verify supervisor pid {} identity: {error:#}",
                state.supervisor_pid
            ));
        }
    }
    state.state = "recovering".into();
    if let Err(error) = system.write_state(&state) {
        errors.push(format!("persist recovering state: {error:#}"));
    }
    let outcome = cleanup_stop_state(system, &mut state, errors)?;
    Ok(match outcome {
        GatewayStopOutcome::Stopped { .. } => GatewayStopOutcome::Stopped {
            stale_recovery: true,
        },
        other => other,
    })
}

fn apply_stop_outcome(
    system: &mut dyn StopSystem,
    state: &mut State,
    errors: Vec<String>,
) -> Result<GatewayStopOutcome> {
    // A stale/forced stop may recover a supervisor that died without its
    // capture cleanup running. Never leave persisted evidence claiming live
    // after the observation owner is gone.
    if state.flow_evidence.freshness == EvidenceFreshness::Live {
        state.flow_evidence.freshness = EvidenceFreshness::Stale;
    }
    state.recovery_errors = errors.clone();
    if errors.is_empty() {
        state.recovery_status = "success".into();
        state.state = "stopped".into();
        system
            .write_state(state)
            .context("persist stopped gateway state")?;
        remove_handoff_file_for_state(state);
        return Ok(GatewayStopOutcome::Stopped {
            stale_recovery: false,
        });
    }
    state.recovery_status = "failed".into();
    state.state = "recovery_failed".into();
    let write_result = system.write_state(state);
    if let Err(error) = write_result {
        state
            .recovery_errors
            .push(format!("persist recovery_failed state: {error:#}"));
    }
    remove_handoff_file_for_state(state);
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
        .map(|line| {
            line.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string()
        })
}

fn snapshot_from_state(state: &State) -> GatewaySnapshot {
    let health = if state.state == "running" && !state.pf_active {
        GatewayHealth::Stale
    } else {
        GatewayHealth::from_persisted_state(&state.state)
    };
    let flow_evidence = flow_evidence_for_health(state, health);
    GatewaySnapshot {
        transport: TransportId::SingBox,
        capabilities: TransportCapabilities::for_transport(TransportId::SingBox),
        health,
        policy: TrafficPolicy::new(state.block_quic),
        traffic: TrafficObservability::singbox(state.block_quic),
        flow_evidence,
        flow_capture_error: state.flow_capture_error.clone(),
        peers: Vec::new(),
        lifecycle: Some(GatewayLifecycleSnapshot {
            instance_id: state.instance_id.clone(),
            supervisor_pid: state.supervisor_pid,
            child_pid: state.singbox_pid,
            started_at: state.started_at,
            last_heartbeat_at: state.last_heartbeat_at,
            exit_code: state.exit_code,
            exit_signal: state.exit_signal,
            exit_reason: state.exit_reason.clone(),
        }),
        recovery: GatewayRecoverySnapshot {
            status: state.recovery_status.clone(),
            errors: state.recovery_errors.clone(),
        },
    }
}

fn health_allows_live_flow(health: GatewayHealth) -> bool {
    matches!(
        health,
        GatewayHealth::Running | GatewayHealth::Starting | GatewayHealth::Stopping
    )
}

/// Project aggregate evidence for a status view. When the runtime owner is not
/// alive/healthy (for example a crashed supervisor still persisted as
/// `running`), never expose `live` flow freshness.
fn flow_evidence_for_health(state: &State, health: GatewayHealth) -> FlowEvidenceSummary {
    let mut summary = FlowEvidenceSummary::from_snapshot(&state.flow_evidence);
    if !health_allows_live_flow(health) {
        summary.mark_stale_if_live();
    }
    summary
}

fn live_health(state: &State) -> GatewayHealth {
    if state.state != "running" {
        return GatewayHealth::from_persisted_state(&state.state);
    }
    let supervisor_alive = alive(state.supervisor_pid);
    let heartbeat_age = now_ms().saturating_sub(state.last_heartbeat_at) / 1000;
    let child_alive = state.singbox_pid.map(alive).unwrap_or(false);
    let tun_present = Command::new("ifconfig")
        .arg(&state.tun)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let network_changed = match crate::gateway::pf::detect(8089).ok() {
        Some(net) => {
            net.interface != state.iface
                || net.lan_cidr != state.cidr
                || (!state.lan_ip.is_empty() && net.lan_ip != state.lan_ip)
        }
        None => true,
    };
    if live_unhealthy(
        supervisor_alive,
        child_alive,
        tun_present,
        state.pf_active,
        heartbeat_age,
        network_changed,
    ) {
        GatewayHealth::Stale
    } else {
        GatewayHealth::Running
    }
}

/// Single health predicate shared by the typed/Web status and the human
/// `gateway status` command so a legacy or manually disabled PF cannot show
/// Running in one surface while Stale in another.
fn live_unhealthy(
    supervisor_alive: bool,
    child_alive: bool,
    tun_present: bool,
    pf_active: bool,
    heartbeat_age_secs: i64,
    network_changed: bool,
) -> bool {
    !supervisor_alive
        || !child_alive
        || !tun_present
        || !pf_active
        || heartbeat_age_secs > 10
        || network_changed
}

/// Typed snapshot of the legacy state file. The file schema remains readable by
/// old binaries; `block_quic` is optional and defaults to false when absent.
pub fn transport_snapshot() -> Result<Option<GatewaySnapshot>> {
    Ok(read_state().map(|state| snapshot_from_state(&state)))
}

/// Typed status view for UI/control callers. The legacy human-readable
/// `gateway status` command remains in [`status`] and keeps its diagnostics.
pub struct SingBoxWebStatus {
    pub status: GatewayStatus,
    pub listen_endpoint: String,
    pub state_updated_at_ms: i64,
    pub error: Option<String>,
}

/// Read-only status for the local web UI, including the TUN endpoint and
/// freshness timestamp. Never mutates supervisor state.
pub fn web_status() -> Option<SingBoxWebStatus> {
    let state = read_state()?;
    let health = live_health(&state);
    let mut snapshot = snapshot_from_state(&state);
    snapshot.health = health;
    if !health_allows_live_flow(health) {
        snapshot.flow_evidence.mark_stale_if_live();
    }
    let tun_inet = tun_inet(&state.tun);
    let listen_endpoint = match tun_inet {
        Some(addr) => format!(
            "TUN {} · inet {} · tunnel {} -> {} · LAN {} ({})",
            state.tun, addr, state.local, state.peer, state.lan_ip, state.iface
        ),
        None => format!(
            "TUN {} · tunnel {} -> {} · LAN {} ({})",
            state.tun, state.local, state.peer, state.lan_ip, state.iface
        ),
    };
    let error = state
        .recovery_errors
        .first()
        .cloned()
        .or_else(|| state.exit_reason.clone());
    Some(SingBoxWebStatus {
        status: GatewayStatus {
            transport: TransportId::SingBox,
            health,
            snapshot: Some(snapshot),
        },
        listen_endpoint,
        state_updated_at_ms: state.last_heartbeat_at,
        error,
    })
}

pub fn transport_status() -> Result<GatewayStatus> {
    let Some(state) = read_state() else {
        return Ok(GatewayStatus::stopped(TransportId::SingBox));
    };
    let health = live_health(&state);
    let mut snapshot = snapshot_from_state(&state);
    snapshot.health = health;
    if !health_allows_live_flow(health) {
        snapshot.flow_evidence.mark_stale_if_live();
    }
    Ok(GatewayStatus {
        transport: TransportId::SingBox,
        health,
        snapshot: Some(snapshot),
    })
}

/// True when the legacy sing-box supervisor state claims an active instance.
/// Used to enforce one active transport before starting native WireGuard.
pub fn singbox_active() -> bool {
    read_state()
        .map(|state| state.state == "running")
        .unwrap_or(false)
}

pub fn status() -> Result<GatewayStatusReport> {
    let Some(state) = read_state() else {
        return Ok(GatewayStatusReport::Stopped);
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
    let current_network = crate::gateway::pf::detect(8089).ok();
    let network_changed = match current_network.as_ref() {
        Some(net) => {
            net.interface != state.iface
                || net.lan_cidr != state.cidr
                || (!state.lan_ip.is_empty() && net.lan_ip != state.lan_ip)
        }
        None => true,
    };
    let unhealthy = live_unhealthy(
        supervisor_alive,
        child_alive,
        tun_present,
        state.pf_active,
        heartbeat_age,
        network_changed,
    );
    let display = if state.state == "running" && unhealthy {
        "stale"
    } else if state.state == "running" {
        "running"
    } else {
        state.state.as_str()
    }
    .to_string();
    let snapshot = snapshot_from_state(&state);
    let traffic = snapshot.traffic;
    let live = matches!(display.as_str(), "running" | "starting" | "stopping");
    let flow_evidence = if live {
        snapshot.flow_evidence
    } else {
        let mut summary = snapshot.flow_evidence;
        summary.mark_stale_if_live();
        summary
    };
    Ok(GatewayStatusReport::Present(Box::new(
        GatewayStatusDetails {
            display,
            state: state.state.clone(),
            instance_id: state.instance_id.clone(),
            supervisor_pid: state.supervisor_pid,
            supervisor_alive,
            singbox_pid: state.singbox_pid,
            child_alive,
            heartbeat_age_secs: heartbeat_age,
            recovery_status: state.recovery_status.clone(),
            recovery_errors: state.recovery_errors.clone(),
            flow_evidence,
            flow_capture_error: state.flow_capture_error.clone(),
            policy_summary: traffic.policy_summary(),
            counters_summary: traffic.counters_summary(),
            tun: state.tun.clone(),
            tun_present,
            tun_addr,
            pf_active: state.pf_active,
            proxy_open,
            expected_interface: state.iface.clone(),
            expected_lan_ip: state.lan_ip.clone(),
            expected_cidr: state.cidr.clone(),
            current_network,
            network_changed,
            exit_code: state.exit_code,
            exit_signal: state.exit_signal,
            exit_reason: state.exit_reason.clone(),
            launchd_service_installed: crate::gateway::launchd::service_installed(),
            log_dir: state.log_dir.clone(),
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn supervisor_command_uses_injected_host_program_and_preserves_argv() {
        let program = Path::new("/opt/proxybot/bin/proxybot-sidecar");
        let singbox = Path::new("/opt/sing-box");
        let devices = Path::new("/tmp/devices.json");
        let cmd = supervisor_command(
            program,
            "inst-1",
            singbox,
            "utun9",
            Some("192.0.2.10"),
            Some(devices),
            true,
        );
        assert_eq!(cmd.get_program(), "/usr/bin/nohup");
        let args: Vec<String> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "/opt/proxybot/bin/proxybot-sidecar",
                "gateway",
                "supervise",
                "--instance",
                "inst-1",
                "--singbox",
                "/opt/sing-box",
                "--tun",
                "utun9",
                "--client-ip",
                "192.0.2.10",
                "--devices",
                "/tmp/devices.json",
                "--block-quic",
            ]
        );
        let minimal = supervisor_command(program, "inst-2", singbox, "utun6", None, None, false);
        let args: Vec<String> = minimal
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "/opt/proxybot/bin/proxybot-sidecar",
                "gateway",
                "supervise",
                "--instance",
                "inst-2",
                "--singbox",
                "/opt/sing-box",
                "--tun",
                "utun6",
            ]
        );
    }

    #[test]
    fn start_rejects_missing_host_program_injection() {
        let err = start(StartOptions {
            host_program: PathBuf::new(),
            block_quic: false,
            singbox: None,
            tun: None,
            client_ip: None,
            devices: None,
        })
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("gateway host program path is required"),
            "unexpected error: {err:#}"
        );
    }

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
        GracefulStopChildAlive,
        GracefulRecoveryFailed,
        GracefulRecoveryFailedChildAlive,
        ExitWithoutTerminal,
    }

    struct FakeStopSystem {
        state: Option<State>,
        supervisor_alive: bool,
        child_alive: bool,
        supervisor_foreign: bool,
        child_foreign: bool,
        supervisor_ownership_error: Option<String>,
        child_ownership_error: Option<String>,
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

        fn supervisor_ownership(&mut self, _state: &State) -> Result<ProcessOwnership> {
            if let Some(message) = self.supervisor_ownership_error.take() {
                return Err(anyhow!(message));
            }
            if self.supervisor_foreign {
                return Ok(ProcessOwnership::Foreign);
            }
            Ok(if self.supervisor_alive {
                ProcessOwnership::Owned
            } else {
                ProcessOwnership::Gone
            })
        }

        fn child_ownership(&mut self, _state: &State) -> Result<ProcessOwnership> {
            if let Some(message) = self.child_ownership_error.take() {
                return Err(anyhow!(message));
            }
            if self.child_foreign {
                return Ok(ProcessOwnership::Foreign);
            }
            Ok(if self.child_alive {
                ProcessOwnership::Owned
            } else {
                ProcessOwnership::Gone
            })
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

        fn signal_supervisor(&mut self, _state: &State, force: bool) -> Result<()> {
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
                OnTerm::GracefulStopChildAlive => {
                    if let Some(state) = self.state.as_mut() {
                        state.state = "stopped".into();
                        state.recovery_status = "success".into();
                        state.recovery_errors.clear();
                    }
                    self.supervisor_alive = false;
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
                OnTerm::GracefulRecoveryFailedChildAlive => {
                    if let Some(state) = self.state.as_mut() {
                        state.state = "recovery_failed".into();
                        state.recovery_status = "failed".into();
                        state.recovery_errors =
                            vec!["supervisor: restore forwarding failed".into()];
                    }
                    self.supervisor_alive = false;
                }
                OnTerm::ExitWithoutTerminal => {
                    self.supervisor_alive = false;
                }
            }
            Ok(())
        }

        fn restore_network(&mut self, _state: &mut State) -> Vec<String> {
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
            supervisor_command: String::new(),
            supervisor_started: String::new(),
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
            previous_forwarding6: "0".into(),
            cidr6: String::new(),
            local6: TUN_IPV6_LOCAL.into(),
            peer6: TUN_IPV6_PEER.into(),
            ipv6_tun_active: false,
            ipv6_routing_active: false,
            pf_enable_token: Some("123456789".into()),
            pf_active: state == "running",
            config: "/tmp/proxybot-test/singbox.json".into(),
            log_dir: "/tmp/proxybot-test".into(),
            block_quic: false,
            handoff_generation: None,
            handoff_file: String::new(),
            flow_evidence: FlowEvidenceSnapshot::default(),
            flow_capture_error: None,
        }
    }

    fn test_start_options() -> StartOptions {
        StartOptions {
            host_program: PathBuf::from("/bin/true"),
            block_quic: false,
            singbox: None,
            tun: None,
            client_ip: None,
            devices: None,
        }
    }

    #[test]
    fn policy_path_prefers_isolated_data_dir_over_sudo_user_profile() {
        let isolated = std::ffi::OsStr::new("/private/tmp/proxybot-isolated/profile");
        assert_eq!(
            policy_path_for(Some(isolated), Some("doug")),
            Some(PathBuf::from(
                "/private/tmp/proxybot-isolated/profile/quic-policy"
            ))
        );
    }

    #[test]
    fn policy_path_falls_back_to_sudo_user_formal_profile_without_override() {
        assert_eq!(
            policy_path_for(None, Some("doug")),
            Some(PathBuf::from(
                "/Users/doug/Library/Application Support/ProxyBot/quic-policy"
            ))
        );
        assert_eq!(
            policy_path_for(Some(std::ffi::OsStr::new("")), Some("doug")),
            {
                Some(PathBuf::from(
                    "/Users/doug/Library/Application Support/ProxyBot/quic-policy",
                ))
            }
        );
        assert_eq!(policy_path_for(None, None), None);
    }

    #[test]
    fn start_rejects_a_concurrent_start_through_the_transition_gate() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let gate = crate::gateway::lease::acquire_transition().expect("test transition gate");
        let error = start(test_start_options()).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("another gateway start is already in progress"),
            "{message}"
        );
        assert_eq!(error.to_string().matches("root").count(), 0, "{message}");
        drop(gate);
    }

    #[test]
    fn start_rejects_a_lease_held_by_the_other_backend() {
        let _serial = crate::gateway::test_support::serial_gateway_lease();
        let guard = crate::gateway::lease::try_acquire(crate::gateway::lease::LeaseRecord::new(
            TransportId::WireGuard,
            "min29-run-test",
        ))
        .expect("test lease");
        let error = start(test_start_options()).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("gateway backend lease is already held by"),
            "{message}"
        );
        assert!(
            message.contains("WireGuard (Release Candidate, opt-in)"),
            "{message}"
        );
        assert!(
            message.contains("SingBox (Beta compatibility)"),
            "{message}"
        );
        drop(guard);
    }

    #[test]
    fn typed_snapshot_maps_state_and_legacy_state_defaults_policy() {
        use crate::gateway::transport::{
            TrafficCounters, TrafficCountersStatus, TrafficHandling, TrafficInspection,
        };
        let mut state = test_state("running");
        state.block_quic = true;
        let snapshot = snapshot_from_state(&state);
        assert_eq!(snapshot.transport, TransportId::SingBox);
        assert_eq!(snapshot.health, GatewayHealth::Running);
        assert!(snapshot.policy.block_quic);
        assert_eq!(snapshot.lifecycle.unwrap().instance_id, "test-instance");
        assert!(
            snapshot.peers.is_empty(),
            "peer enrichment belongs to the adapter"
        );
        // SingBox policy is explicit, but counters are unknown, never fake 0.
        assert_eq!(
            snapshot.traffic.policy.http.handling,
            TrafficHandling::Captured
        );
        assert_eq!(
            snapshot.traffic.policy.dns.handling,
            TrafficHandling::Direct
        );
        assert_eq!(
            snapshot.traffic.policy.dns.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(
            snapshot.traffic.policy.quic.handling,
            TrafficHandling::Blocked
        );
        assert_eq!(
            snapshot.traffic.policy.ipv6.handling,
            TrafficHandling::Unknown
        );
        assert_eq!(snapshot.traffic.counters, TrafficCounters::default());
        assert_eq!(
            snapshot.traffic.counters_status,
            TrafficCountersStatus::Unknown
        );
        assert_eq!(snapshot.traffic.updated_at_ms, None);

        // Policy change updates effective policy without inheriting old state.
        state.block_quic = false;
        let direct = snapshot_from_state(&state);
        assert_eq!(direct.traffic.policy.quic.handling, TrafficHandling::Direct);
        assert_eq!(
            direct.traffic.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(direct.traffic.counters, TrafficCounters::default());
        assert_eq!(
            direct.traffic.counters_status,
            TrafficCountersStatus::Unknown
        );

        let mut legacy = serde_json::to_value(&state).unwrap();
        legacy.as_object_mut().unwrap().remove("block_quic");
        legacy.as_object_mut().unwrap().remove("handoff_generation");
        legacy.as_object_mut().unwrap().remove("handoff_file");
        legacy.as_object_mut().unwrap().remove("pf_enable_token");
        legacy.as_object_mut().unwrap().remove("pf_active");
        legacy.as_object_mut().unwrap().remove("flow_evidence");
        legacy.as_object_mut().unwrap().remove("flow_capture_error");
        legacy
            .as_object_mut()
            .unwrap()
            .remove("previous_forwarding6");
        legacy.as_object_mut().unwrap().remove("cidr6");
        legacy.as_object_mut().unwrap().remove("local6");
        legacy.as_object_mut().unwrap().remove("peer6");
        legacy.as_object_mut().unwrap().remove("ipv6_tun_active");
        legacy
            .as_object_mut()
            .unwrap()
            .remove("ipv6_routing_active");
        let parsed: State = serde_json::from_value(legacy).unwrap();
        assert!(!parsed.block_quic);
        assert_eq!(parsed.handoff_generation, None);
        assert!(parsed.handoff_file.is_empty());
        assert_eq!(parsed.pf_enable_token, None);
        assert!(!parsed.pf_active);
        assert_eq!(parsed.flow_evidence, FlowEvidenceSnapshot::unavailable());
        assert_eq!(parsed.flow_capture_error, None);
        assert!(parsed.previous_forwarding6.is_empty());
        assert!(parsed.cidr6.is_empty());
        assert!(parsed.local6.is_empty());
        assert!(parsed.peer6.is_empty());
        assert!(!parsed.ipv6_tun_active);
        assert!(!parsed.ipv6_routing_active);
        let legacy_snapshot = snapshot_from_state(&parsed);
        // A legacy running state cannot prove PF is active, so health fails
        // closed instead of preserving the old false-positive Running view.
        assert_eq!(legacy_snapshot.health, GatewayHealth::Stale);
        assert!(!legacy_snapshot.policy.block_quic);
        assert_eq!(
            legacy_snapshot.traffic.policy.quic.handling,
            TrafficHandling::Direct
        );
        assert_eq!(legacy_snapshot.traffic.counters, TrafficCounters::default());
        assert_eq!(
            legacy_snapshot.traffic.counters_status,
            TrafficCountersStatus::Unknown
        );
    }

    struct IdleTunSource;

    impl crate::gateway::tun_capture::TunPacketSource for IdleTunSource {
        fn next_event(&mut self) -> crate::gateway::tun_capture::TunPacketSourceEvent {
            thread::sleep(Duration::from_millis(5));
            crate::gateway::tun_capture::TunPacketSourceEvent::Idle
        }
    }

    struct FailTunSource;

    impl crate::gateway::tun_capture::TunPacketSource for FailTunSource {
        fn next_event(&mut self) -> crate::gateway::tun_capture::TunPacketSourceEvent {
            crate::gateway::tun_capture::TunPacketSourceEvent::Failed(
                "injected pcap read failure".into(),
            )
        }
    }

    #[test]
    fn supervisor_flow_sync_tracks_live_stale_and_unavailable_without_fake_zero() {
        let dir =
            std::env::temp_dir().join(format!("proxybot-gw-flow-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut state = test_state("running");
        state.flow_evidence = unavailable_flow_snapshot();
        let resolver = TunContextResolver::new("192.0.2.0/24", Some("192.0.2.10"), None);
        let mut flow =
            TunFlowHandle::from_source(IdleTunSource, pcap::Linktype::NULL, resolver.clone());
        assert!(sync_flow_observation(&mut state, &flow, &dir));
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Live
        );
        assert!(state.flow_evidence.records.is_empty());
        assert_eq!(state.flow_evidence.counters.l3_packets, None);
        assert_eq!(state.flow_evidence.counters.l4_flows, None);
        assert_eq!(state.flow_evidence.updated_at_ms, None);
        // No packet arrived: a heartbeat must stay live-idle without fake zeros.
        assert!(!sync_flow_observation(&mut state, &flow, &dir));
        assert_eq!(state.flow_evidence.counters.l3_packets, None);
        assert_eq!(state.flow_evidence.updated_at_ms, None);

        stop_flow_observation(&mut state, &mut flow, &dir);
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
        assert_eq!(state.flow_evidence.counters.l3_packets, None);

        let mut failed = TunFlowHandle::from_source(FailTunSource, pcap::Linktype::NULL, resolver);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while failed.error().is_none() {
            assert!(
                std::time::Instant::now() < deadline,
                "collector did not fail"
            );
            thread::sleep(Duration::from_millis(10));
        }
        sync_flow_observation(&mut state, &failed, &dir);
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
        assert_eq!(state.flow_evidence.counters.l3_packets, None);
        assert_eq!(state.flow_evidence.counters.l4_flows, None);
        assert!(state
            .flow_capture_error
            .as_deref()
            .unwrap()
            .contains("injected pcap read failure"));
        stop_flow_observation(&mut state, &mut failed, &dir);
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );

        let mut open_failed = TunFlowHandle::unavailable("open BPF failed: permission denied");
        state.flow_capture_error = None;
        sync_flow_observation(&mut state, &open_failed, &dir);
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
        assert_eq!(state.flow_evidence.counters.l4_flows, None);
        assert!(state
            .flow_capture_error
            .as_deref()
            .unwrap()
            .contains("permission denied"));
        stop_flow_observation(&mut state, &mut open_failed, &dir);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_child_crash_and_pf_failure_finalize_observation_as_stale() {
        let dir =
            std::env::temp_dir().join(format!("proxybot-gw-flow-reasons-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let resolver = TunContextResolver::new("192.0.2.0/24", None, None);
        for reason in [
            "supervisor_stop_requested",
            "unexpected_child_exit",
            "signal_terminated",
            "pf_unhealthy",
        ] {
            let mut state = test_state("recovering");
            state.exit_reason = Some(reason.into());
            state.flow_evidence = unavailable_flow_snapshot();
            let mut flow =
                TunFlowHandle::from_source(IdleTunSource, pcap::Linktype::NULL, resolver.clone());
            sync_flow_observation(&mut state, &flow, &dir);
            assert_eq!(
                state.flow_evidence.freshness,
                proxybot_core::EvidenceFreshness::Live
            );
            stop_flow_observation(&mut state, &mut flow, &dir);
            assert_eq!(
                state.flow_evidence.freshness,
                proxybot_core::EvidenceFreshness::Stale,
                "reason {reason}"
            );
            assert_eq!(state.exit_reason.as_deref(), Some(reason));
            assert!(state.flow_capture_error.is_none());
            // The persisted aggregate keeps the terminal freshness and never
            // exposes per-flow rows.
            let persisted: State = serde_json::from_slice(&state_json(&state).unwrap()).unwrap();
            assert_eq!(
                persisted.flow_evidence.freshness,
                proxybot_core::EvidenceFreshness::Stale
            );
            assert!(persisted.flow_evidence.records.is_empty());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn state_json_is_aggregate_only_and_strips_per_flow_endpoints() {
        use crate::gateway::flow_collector::{TunFlowCollector, TunPacketContext};

        let mut state = test_state("running");
        let mut collector = TunFlowCollector::new(4);
        let mut packet = vec![0u8; 44];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&44u16.to_be_bytes());
        packet[8] = 64;
        packet[9] = 6;
        packet[12..16].copy_from_slice(&[192, 0, 2, 10]);
        packet[16..20].copy_from_slice(&[198, 51, 100, 10]);
        packet[20..22].copy_from_slice(&40_000u16.to_be_bytes());
        packet[22..24].copy_from_slice(&443u16.to_be_bytes());
        packet[32] = 0x50;
        collector.ingest(
            &packet,
            &TunPacketContext::observed(1_234, proxybot_core::FlowDirection::DeviceToRemote),
        );
        state.flow_evidence = collector.snapshot();
        assert_eq!(state.flow_evidence.records.len(), 1);

        let json = String::from_utf8(state_json(&state).unwrap()).unwrap();
        assert!(json.contains("\"records\": []"), "{json}");
        assert!(!json.contains("192.0.2.10"));
        assert!(!json.contains("198.51.100.10"));
        assert!(!json.contains("source_ip"));
        assert!(!json.contains("source_port"));
        assert!(!json.contains("destination_port"));
        assert!(!json.contains("payload"));
        let persisted: State = serde_json::from_str(&json).unwrap();
        assert!(persisted.flow_evidence.records.is_empty());
        assert_eq!(persisted.flow_evidence.counters.l3_packets, Some(1));
        assert_eq!(persisted.flow_evidence.counters.l3_bytes, Some(44));
        assert_eq!(persisted.flow_evidence.counters.l4_packets, Some(1));
        assert_eq!(persisted.flow_evidence.counters.l4_flows, Some(1));
        assert_eq!(
            persisted.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Live
        );
        assert_eq!(persisted.flow_evidence.updated_at_ms, Some(1_234));

        state.flow_capture_error = Some("read failed".into());
        let snapshot = snapshot_from_state(&state);
        assert_eq!(snapshot.flow_evidence.counters.l3_packets, Some(1));
        assert_eq!(snapshot.flow_evidence.counters.l4_flows, Some(1));
        assert_eq!(snapshot.flow_capture_error.as_deref(), Some("read failed"));
        let view = proxybot_core::GatewayUiStatus::from_snapshot(
            "singbox_supervisor",
            &snapshot,
            None,
            Some(1_234),
            None,
            2_000,
            true,
        );
        assert_eq!(view.flow_evidence.freshness, "live");
        assert_eq!(view.flow_evidence.counters.l3_packets, Some(1));
        assert_eq!(view.flow_evidence.counters.l4_flows, Some(1));
        assert_eq!(
            view.flow_evidence.capture_error.as_deref(),
            Some("read failed")
        );
        assert_eq!(view.flow_evidence.scope, "l3_l4_metadata_only");
        assert!(!view.flow_evidence.application_plaintext);
        let dead_view = proxybot_core::GatewayUiStatus::from_snapshot(
            "singbox_supervisor",
            &snapshot,
            None,
            Some(1_234),
            None,
            2_000,
            false,
        );
        assert_eq!(dead_view.flow_evidence.freshness, "stale");
    }

    #[test]
    fn stop_recovery_downgrades_live_flow_evidence_to_stale() {
        let mut state = test_state("running");
        state.flow_evidence.freshness = proxybot_core::EvidenceFreshness::Live;
        state.flow_evidence.counters.l3_packets = Some(2);
        let mut system = fake_stop(state.clone(), false, false, OnTerm::GracefulStop);
        let outcome = apply_stop_outcome(&mut system, &mut state, Vec::new()).unwrap();
        assert!(matches!(outcome, GatewayStopOutcome::Stopped { .. }));
        assert_eq!(
            state.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
        assert_eq!(state.flow_evidence.counters.l3_packets, Some(2));
        let written = system.state.as_ref().unwrap();
        assert_eq!(
            written.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
        assert_eq!(written.flow_evidence.counters.l3_packets, Some(2));
    }

    #[test]
    fn stale_runtime_downgrades_live_flow_summary_in_typed_views() {
        let mut state = test_state("running");
        state.flow_evidence.freshness = proxybot_core::EvidenceFreshness::Live;
        state.flow_evidence.counters.l3_packets = Some(7);
        state.pf_active = false;
        let stale = snapshot_from_state(&state);
        assert_eq!(stale.health, GatewayHealth::Stale);
        assert_eq!(
            stale.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
        assert_eq!(stale.flow_evidence.counters.l3_packets, Some(7));

        state.pf_active = true;
        let healthy = snapshot_from_state(&state);
        assert_eq!(healthy.health, GatewayHealth::Running);
        assert_eq!(
            healthy.flow_evidence.freshness,
            proxybot_core::EvidenceFreshness::Live
        );
        assert_eq!(
            flow_evidence_for_health(&state, GatewayHealth::Running).freshness,
            proxybot_core::EvidenceFreshness::Live
        );
        assert_eq!(
            flow_evidence_for_health(&state, GatewayHealth::Stale).freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
        let view = proxybot_core::GatewayUiStatus::from_snapshot(
            "singbox_supervisor",
            &healthy,
            None,
            Some(1_000),
            None,
            2_000,
            false,
        );
        assert_eq!(view.flow_evidence.freshness, "stale");
    }

    #[test]
    fn handoff_key_cleanup_only_removes_matching_instance() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-gw-handoff-cleanup-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("handoff.json");
        let signer =
            crate::gateway::handoff::HandoffSigner::generate_instance_lifetime("other", 1, "net")
                .unwrap();
        signer.write_key_file(&key_file, None).unwrap();
        let mut state = test_state("stopped");
        state.handoff_file = key_file.display().to_string();
        state.log_dir = dir.display().to_string();
        remove_handoff_file_for_state(&state);
        assert!(
            key_file.exists(),
            "another instance's key must not be removed"
        );

        let signer = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "test-instance",
            1,
            "net",
        )
        .unwrap();
        signer.write_key_file(&key_file, None).unwrap();
        remove_handoff_file_for_state(&state);
        assert!(
            !key_file.exists(),
            "matching instance key is removed on stop"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_helpers_restrict_instance_dir_and_config_modes() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("proxybot-gw-private-modes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        set_private_dir(&dir).unwrap();
        assert_eq!(
            fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let file = dir.join("singbox.json");
        fs::write(&file, b"{}").unwrap();
        set_private_file(&file).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = fs::remove_dir_all(&dir);
    }

    fn min99_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("proxybot-gw-{tag}-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn min99_devices_file(dir: &Path) -> PathBuf {
        let path = dir.join("gateway-devices.json");
        fs::write(
            &path,
            "{\"devices\":[{\"device_key\":\"d1\",\"source_ip_cidr\":\"192.168.3.190/32\",\"client_ip\":\"192.168.3.190\"},{\"device_key\":\"d2\",\"source_ip_cidr\":\"192.168.3.191/32\",\"client_ip\":\"192.168.3.191\"}]}\n",
        )
        .unwrap();
        path
    }

    fn min99_supervise_options(devices: Option<PathBuf>, block_quic: bool) -> SuperviseOptions {
        SuperviseOptions {
            instance: "min99-test-instance".into(),
            block_quic,
            singbox: PathBuf::from("/nonexistent/sing-box"),
            tun: "utun9".into(),
            client_ip: None,
            devices,
        }
    }

    fn min99_signer() -> HandoffSigner {
        HandoffSigner::generate_instance_lifetime(
            "min99-test-instance",
            1,
            "en0/192.168.3.1/192.168.3.0/24",
        )
        .unwrap()
    }

    fn min99_config_rules(config: &serde_json::Value) -> &Vec<serde_json::Value> {
        config["route"]["rules"].as_array().unwrap()
    }

    fn min99_has_udp_443_reject(config: &serde_json::Value) -> bool {
        min99_config_rules(config).iter().any(|rule| {
            rule["network"] == serde_json::json!(["udp"])
                && rule["port"] == serde_json::json!(443)
                && rule["action"] == serde_json::json!("reject")
        })
    }

    fn min99_write_fake_singbox(path: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The real `gateway supervise` config preparation (including `--devices`
    /// loading/validation and signed handoff tokens) produces a config that the
    /// real installed sing-box binary accepts for both block_quic on and off.
    /// When no sing-box binary is present the check is reported as UNEXECUTED
    /// instead of being replaced by a model assertion.
    #[test]
    fn supervise_config_with_block_quic_and_devices_passes_real_singbox_check() {
        use crate::gateway::handoff::{HandoffTransport, HandoffVerifier, PeerIdentity};

        let dir = min99_temp_dir("min99-config");
        let devices_path = min99_devices_file(&dir);
        let args = min99_supervise_options(Some(devices_path.clone()), true);
        let signer = min99_signer();

        let devices = load_supervise_devices(&args)
            .unwrap()
            .expect("devices file must load through the supervisor path");
        assert_eq!(devices.len(), 2);
        let config = build_supervise_config(&args, Some(&devices), &signer).unwrap();

        // Device rules are present in the actual config and precede the
        // generic TCP/443 MITM rule; UDP/443 is rejected for block_quic.
        let rules = min99_config_rules(&config);
        let first_device = rules
            .iter()
            .position(|rule| rule["outbound"] == serde_json::json!("proxybot-device-d1"))
            .expect("d1 device rule");
        let second_device = rules
            .iter()
            .position(|rule| rule["outbound"] == serde_json::json!("proxybot-device-d2"))
            .expect("d2 device rule");
        let generic_https = rules
            .iter()
            .position(|rule| {
                rule["network"] == serde_json::json!(["tcp"])
                    && rule["port"] == serde_json::json!(443)
                    && rule["outbound"] == serde_json::json!("mitm")
            })
            .expect("generic TCP/443 rule");
        assert!(first_device < generic_https && second_device < generic_https);
        assert_eq!(
            rules[first_device]["source_ip_cidr"],
            serde_json::json!(["192.168.3.190/32"])
        );
        assert_eq!(
            rules[second_device]["source_ip_cidr"],
            serde_json::json!(["192.168.3.191/32"])
        );
        assert!(min99_has_udp_443_reject(&config));

        // Device outbounds carry verifiable handoff tokens naming the device.
        let key_file = dir.join("handoff.json");
        signer.write_key_file(&key_file, None).unwrap();
        let verifier = HandoffVerifier::new(&key_file);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let outbounds = config["outbounds"].as_array().unwrap();
        let device_outbound = outbounds
            .iter()
            .find(|outbound| outbound["tag"] == serde_json::json!("proxybot-device-d2"))
            .expect("d2 outbound");
        let token = device_outbound["headers"][crate::gateway::handoff::HANDOFF_HEADER_CANONICAL]
            .as_str()
            .unwrap();
        let verified = verifier.verify_token(token, now).unwrap();
        assert_eq!(verified.transport(), HandoffTransport::SingBox);
        assert_eq!(verified.client_ip(), Some("192.168.3.191".parse().unwrap()));
        assert_eq!(
            verified.peer_context().identity,
            PeerIdentity::InferredSourceIp
        );
        assert!(matches!(
            verified.peer(),
            crate::gateway::handoff::HandoffPeer::TunSourceIp {
                display_name: Some(name),
                ..
            } if name == "d2"
        ));

        let config_path = dir.join("singbox.json");
        fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();

        // Block_quic off produces the same device routing without the UDP
        // reject rule; both configs must be accepted by real sing-box.
        let off_args = min99_supervise_options(Some(devices_path), false);
        let off_config = build_supervise_config(&off_args, Some(&devices), &signer).unwrap();
        assert!(!min99_has_udp_443_reject(&off_config));
        assert!(min99_config_rules(&off_config)
            .iter()
            .any(|rule| rule["outbound"] == serde_json::json!("proxybot-device-d1")));
        let off_config_path = dir.join("singbox-off.json");
        fs::write(
            &off_config_path,
            serde_json::to_vec_pretty(&off_config).unwrap(),
        )
        .unwrap();

        match find_singbox(None) {
            Ok(singbox) => {
                eprintln!("REAL sing-box config check using {}", singbox.display());
                assert!(
                    singbox_config_check(&singbox, &config_path),
                    "real sing-box {} rejected the block_quic+devices config",
                    singbox.display()
                );
                assert!(
                    singbox_config_check(&singbox, &off_config_path),
                    "real sing-box {} rejected the devices-only config",
                    singbox.display()
                );
            }
            Err(error) => {
                eprintln!(
                    "UNEXECUTED: real sing-box config check skipped (no binary found): {error}"
                );
            }
        }

        // An invalid/overlapping devices file fails at supervisor load time
        // instead of silently falling back to the generic no-device config.
        let bad_path = dir.join("bad-devices.json");
        fs::write(
            &bad_path,
            "{\"devices\":[{\"device_key\":\"d1\",\"source_ip_cidr\":\"192.168.3.190/32\",\"client_ip\":\"192.168.3.190\"},{\"device_key\":\"d2\",\"source_ip_cidr\":\"192.168.3.190/32\",\"client_ip\":\"192.168.3.191\"}]}\n",
        )
        .unwrap();
        let bad_args = min99_supervise_options(Some(bad_path), true);
        assert!(load_supervise_devices(&bad_args).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    /// The supervisor's check-then-run gate must not spawn `sing-box run` when
    /// `sing-box check` rejects the new config, and must not reuse an older
    /// (default-policy) config. A fake executable stands in for the process
    /// boundary; config generation, check gating and argv are real engine code.
    #[test]
    fn failed_singbox_check_never_spawns_or_falls_back_to_old_config() {
        let dir = min99_temp_dir("min99-gate");
        let args = min99_supervise_options(Some(min99_devices_file(&dir)), true);
        let devices = load_supervise_devices(&args).unwrap().unwrap();
        let signer = min99_signer();
        let config = build_supervise_config(&args, Some(&devices), &signer).unwrap();
        assert!(min99_has_udp_443_reject(&config));
        let config_path = dir.join("singbox.json");
        fs::write(&config_path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        // An older default-policy config exists next to the new one; the gate
        // must only ever pass the new config path to the child.
        let old_config_path = dir.join("previous-singbox.json");
        fs::write(&old_config_path, "{\"old\":true}").unwrap();

        let reject_log = dir.join("reject-check.log");
        let reject_run_marker = dir.join("reject-run.marker");
        let reject_bin = dir.join("singbox-reject-check");
        min99_write_fake_singbox(
            &reject_bin,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = \"run\" ]; then touch '{}'; fi\nexit 1\n",
                reject_log.display(),
                reject_run_marker.display()
            ),
        );
        let error = start_singbox_child(&reject_bin, &config_path).unwrap_err();
        assert!(matches!(error, SingboxStartError::ConfigCheckFailed));
        assert!(error.message().contains("sing-box config check failed"));
        let calls = fs::read_to_string(&reject_log).unwrap();
        assert_eq!(
            calls.lines().collect::<Vec<_>>(),
            vec![format!("check -c {}", config_path.display())],
            "check failure must not spawn sing-box run"
        );
        assert!(
            !reject_run_marker.exists(),
            "run must not be invoked after a failed check"
        );
        assert!(old_config_path.exists());

        // Positive control: after check succeeds, run receives the new config
        // path and copies the actual file it was started with.
        let run_log = dir.join("accept.log");
        let captured_config = dir.join("run-captured-config.json");
        let accept_bin = dir.join("singbox-accept");
        min99_write_fake_singbox(
            &accept_bin,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nif [ \"$1\" = \"check\" ]; then exit 0; fi\nif [ \"$1\" = \"run\" ]; then cp \"$3\" '{}'; sleep 30; fi\n",
                run_log.display(),
                captured_config.display()
            ),
        );
        let mut child = start_singbox_child(&accept_bin, &config_path).unwrap();
        let mut captured = None;
        for _ in 0..200 {
            if let Ok(text) = fs::read_to_string(&captured_config) {
                captured = Some(text);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        let captured = captured.expect("run must copy the config it was started with");
        let ran: serde_json::Value = serde_json::from_str(&captured).unwrap();
        assert!(min99_has_udp_443_reject(&ran));
        assert!(min99_config_rules(&ran)
            .iter()
            .any(|rule| rule["outbound"] == serde_json::json!("proxybot-device-d1")));
        let calls = fs::read_to_string(&run_log).unwrap();
        assert!(
            calls.contains(&format!("check -c {}", config_path.display())),
            "check must run first: {calls}"
        );
        assert!(
            calls.contains(&format!("run -c {}", config_path.display())),
            "run must receive the newly prepared config: {calls}"
        );
        assert!(!calls.contains(&old_config_path.display().to_string()));

        let _ = fs::remove_dir_all(&dir);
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
            supervisor_foreign: false,
            child_foreign: false,
            supervisor_ownership_error: None,
            child_ownership_error: None,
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
    fn non_root_repeated_stop_without_pending_singbox_state_is_idempotent_noop() {
        // Repeated calls with no pending state never require root and never
        // enter the real stop system.
        for _ in 0..2 {
            let gate = stop_gate(false, false).expect("non-root stop without state is a no-op");
            assert_eq!(gate, StopGate::NotRunning);
        }
        // A cleanly stopped state with no live supervisor/child is not pending.
        let clean = test_state("stopped");
        assert!(!state_requires_stop(&clean, false, false));
        assert!(!state_requires_stop(&clean, false, false));
        // Running, stale/partial, recovery_failed, or live process states remain
        // pending so root error/recovery semantics are preserved.
        for state_name in [
            "running",
            "starting",
            "stopping",
            "recovery_failed",
            "exited",
        ] {
            assert!(
                state_requires_stop(&test_state(state_name), false, false),
                "{state_name} must remain pending"
            );
        }
        assert!(state_requires_stop(&clean, true, false));
        assert!(state_requires_stop(&clean, false, true));
    }

    #[test]
    fn non_root_stop_with_active_or_unreadable_singbox_state_keeps_root_error() {
        let error = stop_gate(false, true).unwrap_err();
        assert_eq!(
            error.to_string(),
            "gateway stop requires root: sudo proxybot gateway stop"
        );
        // Root always proceeds to the existing stop/recovery implementation,
        // including when state is absent or pending.
        assert_eq!(stop_gate(true, false).unwrap(), StopGate::Proceed);
        assert_eq!(stop_gate(true, true).unwrap(), StopGate::Proceed);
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
        assert_eq!(
            fake.terminate_calls, 1,
            "no signal to an already exited child"
        );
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
        assert_eq!(
            fake.restore_calls, 1,
            "the same stop must retry remaining network recovery"
        );
        assert!(state
            .recovery_errors
            .iter()
            .any(|error| error.contains("supervisor:")));

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
        assert_eq!(fake.restore_calls, 2);
    }

    #[test]
    fn supervisor_recovery_failure_cleans_live_child_in_same_stop() {
        let mut fake = fake_stop(
            test_state("running"),
            true,
            true,
            OnTerm::GracefulRecoveryFailedChildAlive,
        );
        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        assert!(format!("{error:#}").contains("supervisor: restore forwarding failed"));
        assert_eq!(fake.signals, vec![false]);
        assert_eq!(
            fake.terminate_calls, 1,
            "live child was cleaned in this stop"
        );
        assert!(!fake.child_alive);
        assert_eq!(
            fake.restore_calls, 1,
            "network recovery retried in this stop"
        );
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert!(state
            .recovery_errors
            .iter()
            .any(|error| error.contains("supervisor:")));

        stop_with_system(&mut fake, test_timings()).unwrap();
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
        assert_eq!(fake.restore_calls, 2);
    }

    #[test]
    fn supervisor_success_with_live_child_is_reconciled_and_restored() {
        let mut fake = fake_stop(
            test_state("running"),
            true,
            true,
            OnTerm::GracefulStopChildAlive,
        );
        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.signals, vec![false]);
        assert_eq!(
            fake.terminate_calls, 1,
            "state file success is not trusted alone"
        );
        assert!(!fake.child_alive);
        assert_eq!(fake.restore_calls, 1);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
    }

    #[test]
    fn state_file_stopped_with_live_child_is_reconciled() {
        let mut fake = fake_stop(test_state("stopped"), false, true, OnTerm::StayAlive);
        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.terminate_calls, 1);
        assert!(!fake.child_alive);
        assert_eq!(fake.restore_calls, 1);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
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
        release_failure: bool,
        flushed: Vec<String>,
        written: Vec<String>,
        released: Vec<String>,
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

        fn release_pf(&mut self, token: &str) -> Result<()> {
            self.released.push(token.to_string());
            if self.release_failure {
                bail!("PF release failed")
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn recovery_ops_continue_after_individual_failures() {
        let mut state = test_state("running");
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
            release_failure: false,
            flushed: Vec::new(),
            written: Vec::new(),
            released: Vec::new(),
        };
        let errors = restore_network_using(
            &mut state,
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
        assert_eq!(ops.released, vec!["123456789"]);
        assert_eq!(errors.len(), 3);
        assert!(errors
            .iter()
            .any(|error| error.contains("proxybot-rdr flush failed")));
        assert!(errors
            .iter()
            .any(|error| error.contains("forwarding write failed")));
        assert!(errors
            .iter()
            .any(|error| error.contains("injected recovery failure")));
        assert_eq!(state.pf_enable_token, None);
        assert!(!state.pf_active);

        let mut already_restored = FakeRecoveryOps {
            flush_failures: Vec::new(),
            forwarding: Ok("0".into()),
            write_failure: false,
            release_failure: false,
            flushed: Vec::new(),
            written: Vec::new(),
            released: Vec::new(),
        };
        let errors = restore_network_using(&mut state, &dir, &mut already_restored, None);
        assert!(errors.is_empty());
        assert_eq!(already_restored.flushed.len(), 4);
        assert!(
            already_restored.released.is_empty(),
            "a successfully released token must be cleared and never released again"
        );
        assert!(
            already_restored.written.is_empty(),
            "forwarding change by user is not overwritten"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pf_enable_token_and_status_are_parsed_fail_closed() {
        let out = "No ALTQ support in kernel\npf enabled\nToken : 14048389287748108828\n";
        assert_eq!(parse_pf_enable_token(out).unwrap(), "14048389287748108828");
        assert!(parse_pf_enable_token("pf enabled\n").is_err());
        assert!(parse_pf_enable_token("Token : not-a-number\n").is_err());
        assert!(pf_status_enabled("Status: Enabled for 0 days\n"));
        assert!(!pf_status_enabled("Status: Disabled\n"));
        assert!(!pf_status_enabled("unexpected output\n"));
    }

    #[test]
    fn pf_release_is_idempotent_for_already_released_tokens() {
        assert!(pf_release_failure_is_already_released(
            "pf: token invalid\n"
        ));
        assert!(pf_release_failure_is_already_released(
            "pfctl: pf not enabled\n"
        ));
        assert!(!pf_release_failure_is_already_released(
            "pfctl: Permission denied\n"
        ));
        assert!(!pf_release_failure_is_already_released(""));
    }

    #[test]
    fn start_clears_only_clean_stopped_legacy_pf_tokens() {
        let mut clean = test_state("stopped");
        clean.pf_active = true;
        assert!(clean.pf_enable_token.is_some());
        assert!(clean.pf_active);
        clear_stale_pf_token_for_clean_stopped_state(&mut clean);
        assert_eq!(clean.pf_enable_token, None);
        assert!(!clean.pf_active);

        let mut failed = test_state("recovery_failed");
        failed.recovery_status = "failed".into();
        failed.pf_active = true;
        clear_stale_pf_token_for_clean_stopped_state(&mut failed);
        assert_eq!(
            failed.pf_enable_token.as_deref(),
            Some("123456789"),
            "failed recovery must retain its token for an owned retry"
        );
        assert!(failed.pf_active);

        let mut running = test_state("running");
        clear_stale_pf_token_for_clean_stopped_state(&mut running);
        assert_eq!(running.pf_enable_token.as_deref(), Some("123456789"));
    }

    #[test]
    fn pf_anchor_requires_real_rules_not_stderr_warnings() {
        assert!(!pf_anchor_has_rules(""));
        assert!(!pf_anchor_has_rules(
            "No ALTQ support in kernel\nALTQ related functions disabled\n"
        ));
        assert!(pf_anchor_has_rules(
            "pass in quick on en0 inet from 192.168.64.0/24 to ! 192.168.64.0/24 keep state\n"
        ));
        assert!(pf_anchor_has_rules("block drop in quick on en0 all\n"));
        assert!(!pf_anchor_has_rules("# pass in quick on en0 all\n"));
    }

    #[test]
    fn live_health_fails_closed_without_pf_proof() {
        assert!(!live_unhealthy(true, true, true, true, 1, false));
        assert!(live_unhealthy(true, true, true, false, 1, false));
        assert!(live_unhealthy(false, true, true, true, 1, false));
        assert!(live_unhealthy(true, false, true, true, 1, false));
        assert!(live_unhealthy(true, true, false, true, 1, false));
        assert!(live_unhealthy(true, true, true, true, 11, false));
        assert!(live_unhealthy(true, true, true, true, 1, true));
    }

    #[test]
    fn recovery_reports_pf_release_failure_but_still_flushes_anchor() {
        let mut state = test_state("running");
        let dir = std::env::temp_dir().join(format!(
            "proxybot-recovery-pf-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut ops = FakeRecoveryOps {
            flush_failures: Vec::new(),
            forwarding: Ok("1".into()),
            write_failure: false,
            release_failure: true,
            flushed: Vec::new(),
            written: Vec::new(),
            released: Vec::new(),
        };
        let errors = restore_network_using(&mut state, &dir, &mut ops, None);
        assert_eq!(ops.released, vec!["123456789"]);
        assert_eq!(
            state.pf_enable_token.as_deref(),
            Some("123456789"),
            "a failed release keeps the token for a retry"
        );
        assert!(state.pf_active);
        assert_eq!(ops.flushed.len(), 4);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("PF release failed"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn foreign_supervisor_is_not_signalled() {
        let mut fake = fake_stop(test_state("running"), true, false, OnTerm::StayAlive);
        fake.supervisor_foreign = true;
        stop_with_system(&mut fake, test_timings()).unwrap();
        assert!(fake.signals.is_empty(), "must not signal a foreign PID");
        assert_eq!(fake.state.as_ref().unwrap().state, "stopped");
    }

    #[test]
    fn ownership_verification_error_is_retryable_without_signal() {
        let mut fake = fake_stop(test_state("running"), true, false, OnTerm::GracefulStop);
        fake.supervisor_ownership_error = Some("ps failed".into());

        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("verify supervisor pid 41001 identity"));
        assert!(message.contains("ps failed"));
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert!(state
            .recovery_errors
            .iter()
            .any(|error| error.contains("ps failed")));
        assert!(fake.signals.is_empty());
        assert_eq!(fake.terminate_calls, 0);
        assert_eq!(fake.restore_calls, 0);

        stop_with_system(&mut fake, test_timings()).unwrap();
        assert_eq!(fake.signals, vec![false]);
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "stopped");
        assert_eq!(state.recovery_status, "success");
    }

    #[test]
    fn stopped_state_with_unverified_child_is_not_silently_ok() {
        let mut fake = fake_stop(test_state("stopped"), false, true, OnTerm::StayAlive);
        fake.child_ownership_error = Some("ps failed".into());

        let error = stop_with_system(&mut fake, test_timings()).unwrap_err();
        assert!(format!("{error:#}").contains("verify sing-box pid"));
        let state = fake.state.as_ref().unwrap();
        assert_eq!(state.state, "recovery_failed");
        assert!(state
            .recovery_errors
            .iter()
            .any(|error| error.contains("ps failed")));
        assert!(fake.signals.is_empty());
    }

    #[test]
    fn supervisor_ownership_requires_matching_command_and_start() {
        assert_eq!(
            classify_supervisor_ownership(
                "proxybot gateway supervise --instance i",
                "start",
                "i",
                "proxybot gateway supervise --instance i",
                Some("start"),
            ),
            ProcessOwnership::Owned
        );
        assert_eq!(
            classify_supervisor_ownership(
                "proxybot gateway supervise --instance i",
                "start",
                "i",
                "proxybot gateway supervise --instance other",
                Some("start"),
            ),
            ProcessOwnership::Foreign
        );
        assert_eq!(
            classify_supervisor_ownership(
                "proxybot gateway supervise --instance i",
                "start",
                "i",
                "proxybot gateway supervise --instance i",
                Some("other-start"),
            ),
            ProcessOwnership::Foreign
        );
        assert_eq!(
            classify_supervisor_ownership(
                "proxybot gateway supervise --instance i",
                "Sat Dec 26 09:41:21 2026",
                "i",
                "proxybot gateway supervise --instance i",
                Some("六 12月/26 09:41:21 2026"),
            ),
            ProcessOwnership::Foreign,
            "locale/TZ-dependent ps output must not be compared against canonical capture"
        );
    }

    #[test]
    fn ps_commands_force_deterministic_locale_and_timezone() {
        let mut command = Command::new("ps");
        command
            .env("LC_ALL", "zh_CN.UTF-8")
            .env("LANG", "zh_CN.UTF-8")
            .env("LC_TIME", "zh_CN.UTF-8")
            .env("TZ", "Asia/Shanghai");
        configure_ps_command(&mut command);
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
            envs.get("LC_ALL").and_then(|value| value.as_deref()),
            Some("C")
        );
        assert_eq!(
            envs.get("LANG").and_then(|value| value.as_deref()),
            Some("C")
        );
        assert_eq!(
            envs.get("LC_TIME").and_then(|value| value.as_deref()),
            Some("C")
        );
        assert_eq!(
            envs.get("TZ").and_then(|value| value.as_deref()),
            Some("UTC")
        );

        let ps = ps_command(1, "lstart=");
        let ps_envs: std::collections::HashMap<String, Option<String>> = ps
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            ps_envs.get("LC_ALL").and_then(|value| value.as_deref()),
            Some("C")
        );
        assert_eq!(
            ps_envs.get("TZ").and_then(|value| value.as_deref()),
            Some("UTC")
        );
    }

    #[test]
    fn ps_start_token_is_stable_with_different_external_locale_and_timezone() {
        let pid = std::process::id().to_string();
        let run = |locale: &str, timezone: &str| {
            let mut command = Command::new("ps");
            command.args(["-p", &pid, "-o", "lstart="]);
            command
                .env("LC_ALL", locale)
                .env("LANG", locale)
                .env("LC_TIME", locale)
                .env("TZ", timezone);
            configure_ps_command(&mut command);
            command.output()
        };
        let zh = match run("zh_CN.UTF-8", "Asia/Shanghai") {
            Ok(output) => output,
            // Some sandboxes deny spawning ps; the environment-construction
            // test above still verifies the deterministic override locally.
            Err(_) => return,
        };
        let fr = match run("fr_FR.UTF-8", "Europe/Paris") {
            Ok(output) => output,
            Err(_) => return,
        };
        if !zh.status.success() || !fr.status.success() {
            return;
        }
        assert_eq!(
            String::from_utf8_lossy(&zh.stdout).trim(),
            String::from_utf8_lossy(&fr.stdout).trim()
        );
    }

    #[test]
    fn legacy_supervisor_state_falls_back_to_instance_or_service_command() {
        assert_eq!(
            classify_supervisor_ownership(
                "",
                "",
                "abc",
                "proxybot gateway supervise --instance abc",
                None
            ),
            ProcessOwnership::Owned
        );
        assert_eq!(
            classify_supervisor_ownership(
                "",
                "",
                "abc",
                "proxybot gateway service --singbox x",
                None
            ),
            ProcessOwnership::Owned
        );
        assert_eq!(
            classify_supervisor_ownership("", "", "abc", "unrelated process", None),
            ProcessOwnership::Foreign
        );
    }

    #[test]
    fn child_ownership_requires_recorded_config_argument() {
        assert!(child_command_matches(
            "/tmp/instance/singbox.json",
            "sing-box run -c /tmp/instance/singbox.json"
        ));
        assert!(!child_command_matches(
            "/tmp/instance/singbox.json",
            "sleep 30"
        ));
        assert!(!child_command_matches("", "sing-box run -c /tmp/x"));
    }

    #[test]
    fn signal_if_owned_never_signals_foreign_pid() {
        let mut signals = 0;
        signal_if_owned(
            || Ok(ProcessOwnership::Foreign),
            || {
                signals += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(signals, 0);
        signal_if_owned(
            || Ok(ProcessOwnership::Gone),
            || {
                signals += 1;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(signals, 0);
    }

    #[test]
    fn signal_if_owned_reports_failure_only_while_owned() {
        let mut calls = 0;
        let mut signals = 0;
        let result = signal_if_owned(
            || {
                calls += 1;
                Ok(ProcessOwnership::Owned)
            },
            || {
                signals += 1;
                bail!("kill denied")
            },
        );
        assert!(result.is_err());
        assert_eq!(signals, 1);

        let mut calls = 0;
        let result = signal_if_owned(
            || {
                calls += 1;
                Ok(if calls == 1 {
                    ProcessOwnership::Owned
                } else {
                    ProcessOwnership::Foreign
                })
            },
            || {
                signals += 1;
                bail!("kill denied")
            },
        );
        assert!(
            result.is_ok(),
            "signal failure after identity loss is not an owned-process failure"
        );
        assert_eq!(signals, 2);
    }

    #[test]
    fn child_termination_sequence_skips_foreign_pid() {
        let mut signals = Vec::new();
        terminate_child_sequence(
            42,
            Duration::from_millis(5),
            Duration::from_millis(5),
            || Ok(ProcessOwnership::Foreign),
            |signal, pid| {
                signals.push((signal.to_string(), pid));
                Ok(())
            },
            |_| {},
        )
        .unwrap();
        assert!(signals.is_empty());
    }

    #[test]
    fn child_termination_sequence_terminates_owned_pid() {
        let mut ownership_calls = 0;
        let mut signals = Vec::new();
        terminate_child_sequence(
            42,
            Duration::from_millis(10),
            Duration::from_millis(10),
            || {
                ownership_calls += 1;
                Ok(if ownership_calls <= 2 {
                    ProcessOwnership::Owned
                } else {
                    ProcessOwnership::Gone
                })
            },
            |signal, pid| {
                signals.push((signal.to_string(), pid));
                Ok(())
            },
            |_| thread::sleep(Duration::from_millis(1)),
        )
        .unwrap();
        assert_eq!(signals, vec![("-TERM".to_string(), 42)]);
    }

    #[test]
    fn child_termination_sequence_rechecks_before_kill() {
        let signaled = std::cell::Cell::new(false);
        let mut signals = Vec::new();
        terminate_child_sequence(
            42,
            Duration::from_secs(1),
            Duration::from_secs(1),
            || {
                Ok(if signaled.get() {
                    ProcessOwnership::Foreign
                } else {
                    ProcessOwnership::Owned
                })
            },
            |signal, pid| {
                signals.push((signal.to_string(), pid));
                signaled.set(true);
                Ok(())
            },
            |_| thread::sleep(Duration::from_millis(1)),
        )
        .unwrap();
        assert_eq!(signals, vec![("-TERM".to_string(), 42)]);
    }

    #[test]
    fn child_termination_sequence_fails_if_owned_after_kill() {
        let mut signals = Vec::new();
        let error = terminate_child_sequence(
            42,
            Duration::from_millis(1),
            Duration::from_millis(1),
            || Ok(ProcessOwnership::Owned),
            |signal, pid| {
                signals.push((signal.to_string(), pid));
                Ok(())
            },
            |_| {},
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("still alive"));
        assert_eq!(
            signals,
            vec![("-TERM".to_string(), 42), ("-KILL".to_string(), 42)]
        );
    }

    struct Ipv6RecoveryOps {
        forwarding6: Result<String, String>,
        write6_failure: bool,
        written6: Vec<String>,
    }

    impl RecoveryOps for Ipv6RecoveryOps {
        fn flush_anchor(&mut self, _anchor: &str) -> Result<()> {
            Ok(())
        }

        fn read_forwarding(&mut self) -> Result<String> {
            Ok("0".into())
        }

        fn write_forwarding(&mut self, _value: &str) -> Result<()> {
            Ok(())
        }

        fn read_forwarding6(&mut self) -> Result<String> {
            self.forwarding6.clone().map_err(|error| anyhow!(error))
        }

        fn write_forwarding6(&mut self, value: &str) -> Result<()> {
            self.written6.push(value.to_string());
            if self.write6_failure {
                bail!("IPv6 forwarding write failed")
            } else {
                Ok(())
            }
        }

        fn release_pf(&mut self, _token: &str) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn gateway_pf_rules_gate_ipv6_on_tun_and_lan_prefix() {
        let mut state = test_state("running");
        state.cidr6 = "2001:db8:1::/64".into();
        state.ipv6_tun_active = true;
        let (rules, active) = gateway_pf_rules(&state);
        assert!(active);
        assert!(rules.contains("route-to (utun6 fd50:726f:7879::2) inet6 from 2001:db8:1::/64"));
        assert!(rules.contains("inet from 192.0.2.0/24"));

        state.ipv6_tun_active = false;
        let (rules, active) = gateway_pf_rules(&state);
        assert!(!active);
        assert!(!rules.contains("inet6"));

        state.ipv6_tun_active = true;
        state.cidr6.clear();
        let (_, active) = gateway_pf_rules(&state);
        assert!(
            !active,
            "no trusted LAN IPv6 prefix means no inet6 route-to"
        );
    }

    #[test]
    fn ipv6_anchor_route_detection_requires_inet6_route_to() {
        assert!(!anchor_rules_have_ipv6_route(
            "pass in quick on en0 inet from 192.0.2.0/24 to ! 192.0.2.0/24 keep state\n\
             pass in quick on en0 route-to (utun6 10.255.0.2) inet from 192.0.2.0/24 to ! 192.0.2.0/24 keep state\n"
        ));
        assert!(!anchor_rules_have_ipv6_route(
            "pass in quick on en0 inet6 from 2001:db8:1::/64 to ff00::/8 keep state\n"
        ));
        assert!(anchor_rules_have_ipv6_route(
            "pass in quick on en0 route-to (utun6 fd50:726f:7879::2) inet6 from 2001:db8:1::/64 to ! 2001:db8:1::/64 keep state\n"
        ));
    }

    #[test]
    fn recovery_restores_ipv6_forwarding_only_when_routing_was_active() {
        let dir = std::env::temp_dir().join(format!(
            "proxybot-ipv6-recovery-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut state = test_state("running");
        state.ipv6_routing_active = true;
        state.previous_forwarding6 = "0".into();

        let mut ops = Ipv6RecoveryOps {
            forwarding6: Ok("1".into()),
            write6_failure: false,
            written6: Vec::new(),
        };
        let errors = restore_network_using(&mut state, &dir, &mut ops, None);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(ops.written6, vec!["0"]);

        let mut failed = Ipv6RecoveryOps {
            forwarding6: Ok("1".into()),
            write6_failure: true,
            written6: Vec::new(),
        };
        let errors = restore_network_using(&mut state, &dir, &mut failed, None);
        assert!(errors
            .iter()
            .any(|error| error.contains("restore IPv6 forwarding")));

        // Already zero is a later/user state and must not be overwritten.
        let mut zero = Ipv6RecoveryOps {
            forwarding6: Ok("0".into()),
            write6_failure: false,
            written6: Vec::new(),
        };
        let errors = restore_network_using(&mut state, &dir, &mut zero, None);
        assert!(errors.is_empty());
        assert!(zero.written6.is_empty());

        let mut inactive = test_state("running");
        inactive.ipv6_routing_active = false;
        let mut untouched = Ipv6RecoveryOps {
            forwarding6: Ok("1".into()),
            write6_failure: false,
            written6: Vec::new(),
        };
        let errors = restore_network_using(&mut inactive, &dir, &mut untouched, None);
        assert!(errors.is_empty());
        assert!(untouched.written6.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
