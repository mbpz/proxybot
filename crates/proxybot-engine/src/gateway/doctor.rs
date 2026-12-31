//! Non-printing typed compatibility doctor for the two Gateway backends.
//!
//! The engine never prints here: it returns a typed
//! [`CompatibilityDoctorReport`] and host adapters (Lite CLI/UI) render it.
//!
//! Design rules for this module:
//! * It never executes a user-supplied path. The external sing-box binary is
//!   only stat-ed/checked for executability; version/build-tag compatibility
//!   is reported as `Unknown` with an operator hint, never as success.
//! * It never runs the gateway, creates a TUN interface, installs pf rules or
//!   acquires the durable backend lease. `lease::probe` is a non-destructive
//!   `flock` observation.
//! * It only runs fixed macOS system probes (`ifconfig`, `pfctl` when root).
//! * It never reads or prints key material, handoff tokens or captured
//!   traffic. The WireGuard peer-state check uses the existing secret-free
//!   `preflight_state` and includes no key values.
//! * Anything that cannot be checked is `Unknown`/`Unavailable`, never `Ok`.
//!
//! The report is diagnostic only: `gateway start` still enforces its own
//! authoritative preflight and the engine-owned backend lease.

use crate::gateway::launchd;
use crate::gateway::lease::{self, LeaseStatus};
use crate::gateway::pf;
use crate::gateway::run as gateway_run;
use crate::gateway::transport::{TransportId, LEGACY_DEFAULT_TRANSPORT};
use crate::gateway::wireguard_daemon;
use crate::gateway::wireguard_runtime;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const DOCTOR_SCHEMA_VERSION: u32 = 1;

/// Inputs for the compatibility doctor. `transport: None` inspects the
/// unchanged legacy default; `Some(...)` means the operator explicitly
/// selected that backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityDoctorRequest {
    #[serde(default)]
    pub transport: Option<TransportId>,
    #[serde(default)]
    pub singbox: Option<PathBuf>,
    #[serde(default = "default_tun")]
    pub tun: String,
    #[serde(default)]
    pub wireguard_state: Option<PathBuf>,
    #[serde(default)]
    pub block_quic: bool,
}

fn default_tun() -> String {
    "utun6".into()
}

impl Default for CompatibilityDoctorRequest {
    fn default() -> Self {
        Self {
            transport: None,
            singbox: None,
            tun: default_tun(),
            wireguard_state: None,
            block_quic: false,
        }
    }
}

/// How the effective backend was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorSelectionSource {
    /// No explicit `--transport`; the legacy default still applies.
    LegacyDefault,
    /// Operator explicitly selected the backend.
    Explicit,
}

impl DoctorSelectionSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LegacyDefault => "legacy_default",
            Self::Explicit => "explicit",
        }
    }
}

/// Typed check result. `Unknown` is used whenever the doctor cannot verify a
/// property; it must never be rendered as success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DoctorStatus {
    /// Informational only; does not affect `overall`.
    Info,
    Ok,
    Warning,
    Unknown,
    Blocked,
}

impl DoctorStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Unknown => "unknown",
            Self::Blocked => "blocked",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Ok => "OK",
            Self::Warning => "WARN",
            Self::Unknown => "UNKNOWN",
            Self::Blocked => "BLOCKED",
        }
    }
}

/// One typed compatibility check (machine id + human title + result/hint).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityCheck {
    pub id: String,
    pub title: String,
    pub status: DoctorStatus,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Full typed doctor report. Host adapters format this; the engine prints
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityDoctorReport {
    pub schema_version: u32,
    pub platform: String,
    pub default_transport: TransportId,
    pub effective_transport: TransportId,
    pub selection_source: DoctorSelectionSource,
    pub block_quic: bool,
    pub checks: Vec<CompatibilityCheck>,
    pub overall: DoctorStatus,
}

impl CompatibilityDoctorReport {
    /// True when no check is `Blocked` and none is `Unknown`.
    pub fn fully_verified(&self) -> bool {
        self.overall == DoctorStatus::Ok || self.overall == DoctorStatus::Info
    }
}

fn overall_status(checks: &[CompatibilityCheck]) -> DoctorStatus {
    let mut overall = DoctorStatus::Ok;
    for check in checks {
        overall = match check.status {
            DoctorStatus::Blocked => return DoctorStatus::Blocked,
            DoctorStatus::Unknown if overall != DoctorStatus::Blocked => DoctorStatus::Unknown,
            DoctorStatus::Warning
                if overall != DoctorStatus::Blocked && overall != DoctorStatus::Unknown =>
            {
                DoctorStatus::Warning
            }
            _ => overall,
        };
    }
    if checks
        .iter()
        .all(|check| check.status == DoctorStatus::Info)
    {
        return DoctorStatus::Info;
    }
    overall
}

fn push_check(
    checks: &mut Vec<CompatibilityCheck>,
    id: &str,
    title: &str,
    status: DoctorStatus,
    detail: impl Into<String>,
    hint: Option<String>,
) {
    checks.push(CompatibilityCheck {
        id: id.into(),
        title: title.into(),
        status,
        detail: detail.into(),
        hint,
    });
}

fn effective_uid() -> u32 {
    unsafe { libc::geteuid() }
}

fn executable_bit(path: &std::path::Path) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|error| format!("stat: {error}"))?;
    if !metadata.is_file() {
        return Err("not a regular file".into());
    }
    if metadata.permissions().mode() & 0o111 == 0 {
        return Err("not executable".into());
    }
    Ok(())
}

fn tun_present(tun: &str) -> Option<bool> {
    if tun.is_empty() {
        return None;
    }
    let output = Command::new("/sbin/ifconfig").arg(tun).output().ok()?;
    Some(output.status.success())
}

/// Build the Gateway compatibility doctor report for the selected backend.
/// Side-effect free (no gateway start/stop, no TUN/pf changes, no external
/// user path executed, no lease acquired).
pub fn compatibility_doctor(request: &CompatibilityDoctorRequest) -> CompatibilityDoctorReport {
    let effective = request.transport.unwrap_or(LEGACY_DEFAULT_TRANSPORT);
    let selection_source = if request.transport.is_some() {
        DoctorSelectionSource::Explicit
    } else {
        DoctorSelectionSource::LegacyDefault
    };
    let mut checks = Vec::new();

    // 1. Selection/maturity label. The default remains SingBox Beta
    //    compatibility until MIN-26; nothing here flips it.
    let selection_detail = if selection_source == DoctorSelectionSource::Explicit {
        format!(
            "effective transport: {} (explicit selection); {}",
            effective.display_label(),
            effective.maturity_summary()
        )
    } else {
        format!(
            "no explicit --transport: legacy default remains {} until the MIN-26 GA decision; {}",
            effective.display_label(),
            effective.maturity_summary()
        )
    };
    let selection_hint = match effective {
        TransportId::SingBox => Some(
            "WireGuard Release Candidate opt-in is selected only with `--transport wireguard`; it requires no root/TUN/pf/sing-box."
                .into(),
        ),
        TransportId::WireGuard => Some(
            "Explicit rollback to SingBox Beta compatibility: `sudo proxybot gateway stop`, then `sudo proxybot gateway start --transport singbox` (or the unchanged default `proxybot gateway start`)."
                .into(),
        ),
    };
    push_check(
        &mut checks,
        "backend_selection",
        "backend selection and release stage",
        DoctorStatus::Info,
        selection_detail,
        selection_hint,
    );

    // 2. Engine-owned host-wide durable lease. A non-free observation is a
    //    conflict; an unreadable lease is Unknown, never Free/Ok.
    match lease::probe() {
        LeaseStatus::Free => push_check(
            &mut checks,
            "backend_lease",
            "gateway backend exclusivity lease",
            DoctorStatus::Ok,
            "no Gateway backend holds the host-wide exclusivity lease",
            None,
        ),
        LeaseStatus::Held { record: Some(record) } => {
            let same = record.backend == effective;
            let status = if same {
                DoctorStatus::Warning
            } else {
                DoctorStatus::Blocked
            };
            let mut detail = format!(
                "exclusivity lease is held by {} (owner {}, pid {})",
                record.backend.display_label(),
                record.owner,
                record.pid
            );
            if let Some(instance) = record.instance_id.as_deref() {
                detail.push_str(&format!(" instance {instance}"));
            }
            if same {
                detail.push_str("; the selected backend is already active");
            } else {
                detail.push_str(&format!(
                    "; two backends must never run in parallel; stop it before starting {}",
                    effective.display_label()
                ));
            }
            push_check(
                &mut checks,
                "backend_lease",
                "gateway backend exclusivity lease",
                status,
                detail,
                Some("Run `sudo proxybot gateway stop` (or `proxybot gateway stop` for WireGuard) before switching backends.".into()),
            );
        }
        LeaseStatus::Held { record: None } => push_check(
            &mut checks,
            "backend_lease",
            "gateway backend exclusivity lease",
            DoctorStatus::Blocked,
            "exclusivity lease is held, but the holder record is unavailable; backend ownership cannot be confirmed",
            Some("Stop the active Gateway before switching backends; do not start a second backend.".into()),
        ),
        LeaseStatus::Unavailable { reason } => push_check(
            &mut checks,
            "backend_lease",
            "gateway backend exclusivity lease",
            DoctorStatus::Unknown,
            format!("cannot inspect the gateway backend lease: {reason}"),
            Some("Check /tmp permissions or remove a stale/foreign-owner lease file; exclusivity cannot be verified.".into()),
        ),
    }

    // 3. Legacy state files remain advisory diagnostics (old binaries may
    //    not hold the new lease). Report active state without modifying it.
    let singbox_active = gateway_run::singbox_active();
    let wireguard_state = wireguard_daemon::status_if_present();
    let wireguard_active = wireguard_state
        .as_ref()
        .map(|status| status.alive)
        .unwrap_or(false);
    match (singbox_active, wireguard_active) {
        (false, false) => push_check(
            &mut checks,
            "legacy_backend_state",
            "legacy Gateway state files",
            DoctorStatus::Ok,
            "no legacy Gateway state file reports an active instance",
            None,
        ),
        (true, true) => push_check(
            &mut checks,
            "legacy_backend_state",
            "legacy Gateway state files",
            DoctorStatus::Blocked,
            "legacy state reports both a sing-box supervisor and a WireGuard daemon active",
            Some(
                "Stop both backends and verify no Gateway is listening before restarting one."
                    .into(),
            ),
        ),
        (true, false) | (false, true) => {
            let active_backend = if singbox_active {
                TransportId::SingBox
            } else {
                TransportId::WireGuard
            };
            let status = if active_backend == effective {
                DoctorStatus::Warning
            } else {
                DoctorStatus::Blocked
            };
            let mut detail = format!(
                "legacy state reports {} active (state file is advisory; the engine lease is authoritative on start)",
                active_backend.display_label()
            );
            if active_backend != effective {
                detail.push_str(&format!(
                    "; stop it before starting {}",
                    effective.display_label()
                ));
            }
            push_check(
                &mut checks,
                "legacy_backend_state",
                "legacy Gateway state files",
                status,
                detail,
                Some("Run the corresponding `gateway stop` before switching backends.".into()),
            );
        }
    }

    // 4. Policy toggle: WireGuard preflight rejects --block-quic because UDP
    //    is always blocked/uninspected; SingBox supports the toggle.
    if effective == TransportId::WireGuard {
        if request.block_quic {
            push_check(
                &mut checks,
                "policy_toggle",
                "block_quic policy",
                DoctorStatus::Blocked,
                "block_quic toggle is unsupported for WireGuard; UDP/QUIC is always fail-closed blocked/uninspected in this release",
                Some("Drop --block-quic when starting `--transport wireguard`.".into()),
            );
        } else {
            push_check(
                &mut checks,
                "policy_toggle",
                "block_quic policy",
                DoctorStatus::Ok,
                "WireGuard policy is fail-closed: DNS relay, UDP/QUIC blocked/uninspected, IPv6 blocked; no --block-quic needed",
                None,
            );
        }
    } else if request.block_quic {
        push_check(
            &mut checks,
            "policy_toggle",
            "block_quic policy",
            DoctorStatus::Ok,
            "SingBox supports --block-quic: UDP/443 is blocked instead of direct",
            None,
        );
    } else {
        push_check(
            &mut checks,
            "policy_toggle",
            "block_quic policy",
            DoctorStatus::Ok,
            "SingBox default policy: UDP/QUIC direct/uninspected unless --block-quic is passed",
            None,
        );
    }

    // 5. Local capture proxy listener (required for SingBox start; needed for
    //    WireGuard TCP/MITM handoff to reach capture).
    let proxy_open = gateway_run::proxyport_open();
    match (effective, proxy_open) {
        (TransportId::SingBox, true) => push_check(
            &mut checks,
            "local_capture_proxy",
            "local capture proxy",
            DoctorStatus::Ok,
            "ProxyBot is listening on 127.0.0.1:8088",
            None,
        ),
        (TransportId::SingBox, false) => push_check(
            &mut checks,
            "local_capture_proxy",
            "local capture proxy",
            DoctorStatus::Blocked,
            "ProxyBot is not listening on 127.0.0.1:8088; sing-box start requires `proxybot start` first",
            Some("Start `proxybot start` as the normal user before the Gateway.".into()),
        ),
        (TransportId::WireGuard, true) => push_check(
            &mut checks,
            "local_capture_proxy",
            "local capture proxy",
            DoctorStatus::Ok,
            "ProxyBot is listening on 127.0.0.1:8088; WireGuard TCP/MITM handoff target 127.0.0.1:8089 is provided by `proxybot start`",
            None,
        ),
        (TransportId::WireGuard, false) => push_check(
            &mut checks,
            "local_capture_proxy",
            "local capture proxy",
            DoctorStatus::Warning,
            "ProxyBot local capture proxy is not listening on 127.0.0.1:8088; the WireGuard tunnel can start, but TCP/MITM handoff to 127.0.0.1:8089 fails until `proxybot start` runs",
            Some("Start `proxybot start` before relying on capture through the tunnel.".into()),
        ),
    }

    // 6. LaunchDaemon: it only carries the sing-box compatibility arguments,
    //    and `gateway start` (default SingBox) delegates to it when installed.
    if launchd::service_installed() {
        push_check(
            &mut checks,
            "launchd_service",
            "Gateway LaunchDaemon",
            DoctorStatus::Warning,
            "a Gateway LaunchDaemon is installed; `gateway start` delegates to its configured sing-box arguments, and WireGuard start ignores it",
            Some("Uninstall with `sudo proxybot gateway uninstall-service` or verify its arguments before switching backends.".into()),
        );
    } else {
        push_check(
            &mut checks,
            "launchd_service",
            "Gateway LaunchDaemon",
            DoctorStatus::Ok,
            "no Gateway LaunchDaemon is installed",
            None,
        );
    }

    match effective {
        TransportId::SingBox => {
            // Root
            if effective_uid() == 0 {
                push_check(
                    &mut checks,
                    "privileges",
                    "root privilege",
                    DoctorStatus::Ok,
                    "running as root",
                    None,
                );
            } else {
                push_check(
                    &mut checks,
                    "privileges",
                    "root privilege",
                    DoctorStatus::Blocked,
                    "SingBox Beta compatibility requires root for TUN/pf/sing-box supervision",
                    Some(
                        "Start with `sudo proxybot gateway start` (or `--transport singbox`)."
                            .into(),
                    ),
                );
            }
            // Default-route/LAN detection (fixed system commands, read-only).
            match pf::detect(8089) {
                Ok(config) => push_check(
                    &mut checks,
                    "network_detection",
                    "default interface and LAN detection",
                    DoctorStatus::Ok,
                    format!(
                        "detected interface {}, LAN {}/{}",
                        config.interface, config.lan_ip, config.lan_cidr
                    ),
                    None,
                ),
                Err(error) => push_check(
                    &mut checks,
                    "network_detection",
                    "default interface and LAN detection",
                    DoctorStatus::Unknown,
                    format!("cannot detect default interface/LAN: {error:#}"),
                    Some("Check the active Wi-Fi/Ethernet route; sing-box start also detects this under root.".into()),
                ),
            }
            // TUN: doctor must not create one, so absence is Unknown, not Ok.
            match tun_present(&request.tun) {
                Some(true) => push_check(
                    &mut checks,
                    "tun_interface",
                    "TUN interface",
                    DoctorStatus::Warning,
                    format!(
                        "TUN interface {} already exists; Gateway will not reuse it (omitting --tun auto-selects a free interface)",
                        request.tun
                    ),
                    Some("Pass a free `--tun <NAME>`, omit `--tun` to auto-select one (prefers utun6), or stop the process using it.".into()),
                ),
                Some(false) | None => push_check(
                    &mut checks,
                    "tun_interface",
                    "TUN interface",
                    DoctorStatus::Unknown,
                    format!(
                        "TUN interface {} is not present; the doctor does not create TUN interfaces, so TUN creation is verified only by an actual root start",
                        request.tun
                    ),
                    Some("Sing-box creates the TUN under root at start; if it fails, check `sudo proxybot gateway start` logs under /tmp/proxybot-gateway.".into()),
                ),
            }
            // pf: only run the fixed pfctl probe when root; otherwise Unknown.
            let pfctl = std::path::Path::new("/sbin/pfctl");
            if !pfctl.is_file() {
                push_check(
                    &mut checks,
                    "pf_rules",
                    "pf firewall",
                    DoctorStatus::Blocked,
                    "pfctl not found at /sbin/pfctl",
                    Some("macOS TUN/pf Gateway requires the system pfctl.".into()),
                );
            } else if effective_uid() != 0 {
                push_check(
                    &mut checks,
                    "pf_rules",
                    "pf firewall",
                    DoctorStatus::Unknown,
                    "pf state is not inspected without root; start installs the pf anchor under sudo",
                    Some("Run `sudo proxybot gateway doctor --transport singbox` to inspect pf, or verify `pfctl -s info` manually.".into()),
                );
            } else {
                match Command::new("/sbin/pfctl").args(["-s", "info"]).output() {
                    Ok(output) if output.status.success() => {
                        let text = String::from_utf8_lossy(&output.stdout);
                        if text.contains("Disabled") {
                            push_check(
                                &mut checks,
                                "pf_rules",
                                "pf firewall",
                                DoctorStatus::Warning,
                                "pf is currently disabled; start enables it under root and installs the anchor",
                                None,
                            );
                        } else {
                            push_check(
                                &mut checks,
                                "pf_rules",
                                "pf firewall",
                                DoctorStatus::Ok,
                                "pfctl -s info succeeded",
                                None,
                            );
                        }
                    }
                    Ok(output) => push_check(
                        &mut checks,
                        "pf_rules",
                        "pf firewall",
                        DoctorStatus::Unknown,
                        format!("pfctl -s info exited with {}", output.status),
                        Some("Verify pf with `sudo pfctl -s info`.".into()),
                    ),
                    Err(error) => push_check(
                        &mut checks,
                        "pf_rules",
                        "pf firewall",
                        DoctorStatus::Unknown,
                        format!("cannot run /sbin/pfctl -s info: {error}"),
                        None,
                    ),
                }
            }
            // External sing-box binary: stat only, never execute.
            match gateway_run::find_singbox(request.singbox.as_deref()) {
                Ok(path) => match executable_bit(&path) {
                    Ok(()) => push_check(
                        &mut checks,
                        "external_singbox_binary",
                        "external sing-box binary",
                        DoctorStatus::Ok,
                        format!(
                            "found {} (external GPL-3.0 sing-box; ProxyBot does not bundle or redistribute it)",
                            path.display()
                        ),
                        Some("The operator is responsible for the binary's GPL compliance and installation.".into()),
                    ),
                    Err(reason) => push_check(
                        &mut checks,
                        "external_singbox_binary",
                        "external sing-box binary",
                        DoctorStatus::Blocked,
                        format!("found {} but it is unusable: {reason}", path.display()),
                        Some("Point `--singbox <PATH>` at an executable sing-box v1.14.4-compatible build with -tags with_gvisor.".into()),
                    ),
                },
                Err(error) => push_check(
                    &mut checks,
                    "external_singbox_binary",
                    "external sing-box binary",
                    DoctorStatus::Blocked,
                    format!("sing-box binary not found: {error:#}"),
                    Some("Install sing-box v1.14.4-compatible built with -tags with_gvisor or pass `--singbox <PATH>`; ProxyBot does not bundle it.".into()),
                ),
            }
            // Version/build tags cannot be verified without executing the
            // external binary, which this doctor deliberately never does.
            push_check(
                &mut checks,
                "singbox_version_compatibility",
                "sing-box version compatibility",
                DoctorStatus::Unknown,
                "version/build tags are not verified: the doctor does not execute external binaries (including a user-supplied --singbox path). Expected baseline: sing-box v1.14.4-compatible built with -tags with_gvisor; startup runs `sing-box check` under root",
                Some("Verify manually with the operator-installed binary's `version` output and confirm with_gvisor before starting.".into()),
            );
            push_check(
                &mut checks,
                "wireguard_rc_optin",
                "WireGuard Release Candidate opt-in",
                DoctorStatus::Info,
                "WireGuard (Release Candidate, opt-in) is not selected; its peers.json state and device rows are left untouched by the SingBox Beta compatibility backend",
                Some("WireGuard requires explicit `--transport wireguard`; the default does not flip before MIN-26.".into()),
            );
        }
        TransportId::WireGuard => {
            push_check(
                &mut checks,
                "privileges",
                "root privilege",
                DoctorStatus::Ok,
                format!(
                    "root is not required for WireGuard Release Candidate opt-in (effective uid {})",
                    effective_uid()
                ),
                None,
            );
            let state_path = request.wireguard_state.clone().unwrap_or_else(|| {
                crate::platform::data_dir()
                    .join("wireguard")
                    .join("peers.json")
            });
            match wireguard_runtime::preflight_state(&state_path) {
                Ok(()) => push_check(
                    &mut checks,
                    "wireguard_prerequisites",
                    "WireGuard peer state",
                    DoctorStatus::Ok,
                    format!(
                        "WireGuard peer state is initialized at {} (no key material is read or displayed by the doctor)",
                        state_path.display()
                    ),
                    None,
                ),
                Err(error) => push_check(
                    &mut checks,
                    "wireguard_prerequisites",
                    "WireGuard peer state",
                    DoctorStatus::Blocked,
                    format!(
                        "WireGuard peer state is not ready at {}: {error:#}",
                        state_path.display()
                    ),
                    Some("Initialize it with `proxybot gateway peer add <NAME> --state <FILE> --qr terminal`, then start with `--transport wireguard --wg-state <FILE>`.".into()),
                ),
            }
            push_check(
                &mut checks,
                "singbox_compat_optin",
                "SingBox Beta compatibility prerequisites",
                DoctorStatus::Info,
                "SingBox Beta compatibility (root, TUN/pf, launchd and external GPL-3.0 sing-box; not bundled) is not selected, so those are not required for the WireGuard Release Candidate opt-in",
                Some("Rollback to the Beta compatibility backend is explicit: stop WireGuard, then `sudo proxybot gateway start --transport singbox`.".into()),
            );
        }
    }

    push_check(
        &mut checks,
        "migration_and_rollback",
        "migration and rollback",
        DoctorStatus::Info,
        "switching backends only changes which transport starts; WireGuard peers.json schema, the device registry, legacy /tmp/proxybot-gateway state.json and SQLite history are not rewritten, and no data is deleted",
        Some("Stop the active backend first (both share one engine lease). WireGuard -> SingBox: `proxybot gateway stop` then `sudo proxybot gateway start --transport singbox`. SingBox -> WireGuard: `sudo proxybot gateway stop` then `proxybot gateway start --transport wireguard --wg-state <FILE>`. Steps are repeatable; the legacy default remains SingBox until MIN-26.".into()),
    );

    let overall = overall_status(&checks);
    CompatibilityDoctorReport {
        schema_version: DOCTOR_SCHEMA_VERSION,
        platform: "macos".into(),
        default_transport: LEGACY_DEFAULT_TRANSPORT,
        effective_transport: effective,
        selection_source,
        block_quic: request.block_quic,
        checks,
        overall,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "proxybot-gateway-doctor-{label}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn check<'a>(report: &'a CompatibilityDoctorReport, id: &str) -> &'a CompatibilityCheck {
        report
            .checks
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("missing check {id}"))
    }

    fn unique_tun() -> String {
        format!(
            "utun{}",
            600 + (COUNTER.fetch_add(1, Ordering::Relaxed) % 100)
        )
    }

    #[test]
    fn default_selection_is_still_singbox_beta_compatibility() {
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            tun: unique_tun(),
            ..CompatibilityDoctorRequest::default()
        });
        assert_eq!(report.default_transport, TransportId::SingBox);
        assert_eq!(report.effective_transport, TransportId::SingBox);
        assert_eq!(
            report.selection_source,
            DoctorSelectionSource::LegacyDefault
        );
        let selection = check(&report, "backend_selection");
        assert_eq!(selection.status, DoctorStatus::Info);
        assert!(selection.detail.contains("SingBox (Beta compatibility)"));
        assert!(selection.detail.contains("legacy default"));
        assert!(selection.detail.contains("MIN-26"));
        assert!(selection.detail.contains("root"));
        assert!(selection.detail.contains("GPL-3.0"));
        assert!(
            selection.detail.contains("not bundled")
                || selection.detail.contains("does not bundle")
        );
        assert!(!selection.detail.contains("Release default is WireGuard"));
        assert!(selection.detail.contains("TUN/pf"));
        assert!(
            !report.fully_verified(),
            "unknown checks must not report fully verified"
        );
        assert_ne!(report.overall, DoctorStatus::Ok);
    }

    #[test]
    fn explicit_wireguard_is_rc_opt_in_and_requires_peer_state() {
        let missing = temp_path("missing-peers.json");
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::WireGuard),
            singbox: None,
            tun: unique_tun(),
            wireguard_state: Some(missing.clone()),
            block_quic: false,
        });
        assert_eq!(report.effective_transport, TransportId::WireGuard);
        assert_eq!(report.selection_source, DoctorSelectionSource::Explicit);
        let selection = check(&report, "backend_selection");
        assert!(selection
            .detail
            .contains("WireGuard (Release Candidate, opt-in)"));
        assert!(selection.detail.contains("explicit selection"));
        assert!(selection.detail.contains("no root/TUN/pf/sing-box"));
        assert_eq!(check(&report, "privileges").status, DoctorStatus::Ok);
        let state = check(&report, "wireguard_prerequisites");
        assert_eq!(state.status, DoctorStatus::Blocked);
        assert!(state.detail.contains("not ready"));
        assert!(state.detail.contains("peers.json"));
        assert_eq!(report.overall, DoctorStatus::Blocked);
        assert!(!report.fully_verified());
        let migration = check(&report, "migration_and_rollback");
        assert!(migration
            .hint
            .as_deref()
            .unwrap_or_default()
            .contains("--transport singbox"));
        assert!(migration.detail.contains("SQLite"));
        assert!(migration.detail.contains("device registry"));
        assert!(migration.detail.contains("state.json"));
    }

    #[test]
    fn wireguard_doctor_accepts_initialized_state_without_printing_secrets() {
        let dir = temp_path("state-dir");
        fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("peers.json");
        let mut manager = crate::gateway::wireguard_peer::WireGuardPeerManager::open_or_init(
            &state_path,
            crate::gateway::wireguard_peer::WireGuardServerConfig::default(),
        )
        .unwrap();
        let delivery = manager
            .add_peer("Doctor Phone", Some("192.0.2.90"))
            .unwrap();
        let device_private = delivery.device_private_key_base64().to_string();
        let server_private = manager
            .runtime_material()
            .unwrap()
            .server_private_key_base64()
            .to_string();
        drop(manager);
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::WireGuard),
            singbox: None,
            tun: unique_tun(),
            wireguard_state: Some(state_path.clone()),
            block_quic: false,
        });
        let state = check(&report, "wireguard_prerequisites");
        assert_eq!(state.status, DoctorStatus::Ok, "{state:?}");
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains(&device_private), "device private key leaked");
        assert!(!json.contains(&server_private), "server private key leaked");
        assert!(!state.detail.contains(&device_private));
        assert!(!state.detail.contains(&server_private));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wireguard_doctor_blocks_block_quic_toggle_like_preflight() {
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::WireGuard),
            singbox: None,
            tun: unique_tun(),
            wireguard_state: Some(temp_path("block-quic-peers.json")),
            block_quic: true,
        });
        let policy = check(&report, "policy_toggle");
        assert_eq!(policy.status, DoctorStatus::Blocked);
        assert!(policy.detail.contains("block_quic"));
        assert!(policy.detail.contains("blocked/uninspected"));
        assert_eq!(report.overall, DoctorStatus::Blocked);
    }

    #[test]
    fn doctor_never_executes_a_user_supplied_singbox_path_or_claims_version_ok() {
        let dir = temp_path("fake-singbox-dir");
        fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("executed.marker");
        let fake = dir.join("sing-box");
        fs::write(&fake, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::SingBox),
            singbox: Some(fake.clone()),
            tun: unique_tun(),
            wireguard_state: None,
            block_quic: false,
        });
        assert!(!marker.exists(), "doctor executed the user-supplied path");
        let binary = check(&report, "external_singbox_binary");
        assert_eq!(binary.status, DoctorStatus::Ok, "{binary:?}");
        assert!(binary.detail.contains("not bundle") || binary.detail.contains("does not bundle"));
        let version = check(&report, "singbox_version_compatibility");
        assert_eq!(version.status, DoctorStatus::Unknown);
        assert!(version.detail.contains("not verified"));
        assert!(version.detail.contains("with_gvisor"));
        assert!(!report.fully_verified());
        assert_ne!(report.overall, DoctorStatus::Ok);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_non_executable_singbox_is_blocked_not_unknown_success() {
        let missing = temp_path("no-such-singbox");
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::SingBox),
            singbox: Some(missing),
            tun: unique_tun(),
            wireguard_state: None,
            block_quic: false,
        });
        assert_eq!(
            check(&report, "external_singbox_binary").status,
            DoctorStatus::Blocked
        );

        let dir = temp_path("non-exec-singbox-dir");
        fs::create_dir_all(&dir).unwrap();
        let not_exec = dir.join("sing-box");
        fs::write(&not_exec, "not executable").unwrap();
        fs::set_permissions(&not_exec, fs::Permissions::from_mode(0o644)).unwrap();
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::SingBox),
            singbox: Some(not_exec),
            tun: unique_tun(),
            wireguard_state: None,
            block_quic: false,
        });
        let binary = check(&report, "external_singbox_binary");
        assert_eq!(binary.status, DoctorStatus::Blocked);
        assert!(binary.detail.contains("not executable"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn report_serializes_with_typed_status_and_redacted_metadata_only() {
        let report = compatibility_doctor(&CompatibilityDoctorRequest {
            transport: Some(TransportId::WireGuard),
            singbox: None,
            tun: unique_tun(),
            wireguard_state: Some(temp_path("serialize-peers.json")),
            block_quic: false,
        });
        let json = serde_json::to_string(&report).unwrap();
        let parsed: CompatibilityDoctorReport = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, report);
        assert!(json.contains("\"effective_transport\":\"wireguard\""));
        assert!(
            json.contains("\"overall\":\"blocked\"") || json.contains("\"overall\":\"warning\"")
        );
        assert!(json.contains("\"status\":\"info\""));
        assert!(json.contains("\"id\":\"migration_and_rollback\""));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        assert!(now > 0);
    }
}
